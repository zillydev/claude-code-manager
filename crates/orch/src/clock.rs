//! The daemon's time, injected: the machine reads `now` from it and the daemon's loop asks it how long it may block
//! before the machine's next deadline. `SystemClock` is the real one; on a `VirtualClock` nothing passes until a test
//! advances it, and each advance wakes the loop, so every timer (quiet, idle TTL, the daemon's own exit) is tested
//! with no wall-clock wait at all.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::machine::Millis;

/// What a clock calls when its time jumps.
pub type Wake = Box<dyn Fn() + Send + Sync>;

pub trait Clock: Send + Sync {
    fn now(&self) -> Millis;
    /// How long a loop may block for input before `deadline` (on this clock) passes; `None` blocks until input comes,
    /// which a virtual clock's advance sends.
    fn wait_budget(&self, deadline: Option<Millis>) -> Option<Duration>;
    /// Calls `wake` on every later jump of time. A real clock never jumps.
    fn on_advance(&self, wake: Wake);
}

/// Epoch milliseconds that never go back: the wall clock read once at start, then the monotonic clock's progress, so
/// journal stamps read as dates and a clock change never moves a deadline.
pub struct SystemClock {
    start: Instant,
    epoch_ms: Millis,
}

impl SystemClock {
    pub fn new() -> SystemClock {
        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        SystemClock {
            start: Instant::now(),
            epoch_ms: u64::try_from(epoch.as_millis()).unwrap_or(0),
        }
    }
}

impl Default for SystemClock {
    fn default() -> SystemClock {
        SystemClock::new()
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Millis {
        self.epoch_ms
            .saturating_add(u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX))
    }

    fn wait_budget(&self, deadline: Option<Millis>) -> Option<Duration> {
        deadline.map(|at| Duration::from_millis(at.saturating_sub(self.now())))
    }

    fn on_advance(&self, wake: Wake) {
        drop(wake);
    }
}

/// Time that moves only when a test says. Clones share it.
#[derive(Clone, Default)]
pub struct VirtualClock {
    now: Arc<AtomicU64>,
    wakes: Arc<Mutex<Vec<Wake>>>,
}

impl VirtualClock {
    pub fn new() -> VirtualClock {
        VirtualClock::default()
    }

    /// Moves time on by `ms` and wakes every loop waiting on this clock.
    pub fn advance(&self, ms: Millis) {
        self.now.fetch_add(ms, Ordering::SeqCst);
        for wake in self
            .wakes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
        {
            wake();
        }
    }
}

impl Clock for VirtualClock {
    fn now(&self) -> Millis {
        self.now.load(Ordering::SeqCst)
    }

    fn wait_budget(&self, deadline: Option<Millis>) -> Option<Duration> {
        // A deadline already passed is due now; any later one waits for an advance.
        deadline
            .filter(|at| *at <= self.now())
            .map(|_| Duration::ZERO)
    }

    fn on_advance(&self, wake: Wake) {
        self.wakes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(wake);
    }
}
