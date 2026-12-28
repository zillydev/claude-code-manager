//! Daemon deadlines use monotonic time. Hosts, peers and journals share wall timestamps with the desktop.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::machine::Millis;

/// What a clock calls when its time jumps.
pub type Wake = Box<dyn Fn() + Send + Sync>;

pub trait Clock: Send + Sync {
    /// Monotonic milliseconds for the machine's deadlines and intervals.
    fn now(&self) -> Millis;
    /// Unix milliseconds for timestamps shared with other processes.
    fn epoch_ms(&self) -> Millis;
    /// How long a loop may block for input before `deadline` (on this clock) passes; `None` blocks until input comes,
    /// which a virtual clock's advance sends.
    fn wait_budget(&self, deadline: Option<Millis>) -> Option<Duration>;
    /// A virtual clock wakes blocked loops when a test advances it.
    fn on_advance(&self, wake: Wake);
}

/// On macOS, time asleep advances the wall clock while `Instant` stands still.
pub fn system_epoch_ms() -> Millis {
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(epoch.as_millis()).unwrap_or(u64::MAX)
}

pub struct SystemClock {
    start: Instant,
    // Host start times qualify request IDs across daemon restarts.
    origin_ms: Millis,
}

impl SystemClock {
    pub fn new() -> SystemClock {
        SystemClock {
            start: Instant::now(),
            origin_ms: system_epoch_ms(),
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
        self.origin_ms
            .saturating_add(u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX))
    }

    fn epoch_ms(&self) -> Millis {
        system_epoch_ms()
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
    slept: Arc<AtomicU64>,
    rewound: Arc<AtomicU64>,
    wakes: Arc<Mutex<Vec<Wake>>>,
}

impl VirtualClock {
    pub fn new() -> VirtualClock {
        VirtualClock::default()
    }

    /// Simulates a Mac asleep while its monotonic clock stands still.
    pub fn advance_wall(&self, ms: Millis) {
        self.slept.fetch_add(ms, Ordering::SeqCst);
        self.advance(0);
    }

    pub fn rewind_wall(&self, ms: Millis) {
        self.rewound
            .fetch_add(ms.min(self.epoch_ms()), Ordering::SeqCst);
        self.advance(0);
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
    fn epoch_ms(&self) -> Millis {
        self.now()
            .saturating_add(self.slept.load(Ordering::SeqCst))
            .saturating_sub(self.rewound.load(Ordering::SeqCst))
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_stamps_do_not_extrapolate_from_daemon_uptime() {
        let mut clock = SystemClock::new();
        clock.origin_ms -= 9_458_000;
        let before = system_epoch_ms();
        let stamp = clock.epoch_ms();
        assert!(
            (before..=system_epoch_ms()).contains(&stamp),
            "sample wall time for each stamp, independent of daemon uptime"
        );
        assert!(
            clock.now() < stamp,
            "a clock jump must leave monotonic deadlines alone"
        );
    }
}
