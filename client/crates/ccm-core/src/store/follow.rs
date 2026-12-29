//! A live tail on a thread of its own: core's watcher wakes it (or `refresh`, for a change the watcher may not see), it
//! lets the burst settle, steps the `Tail` and hands the delta on. Dropping the `Follower` drops the watcher and its own
//! sender, the thread's last, so the thread ends.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ccm_domain::Provider;
use ccm_domain::backend::transcript::TranscriptDelta;
use claude_code_manager_core::store::watcher::{FileWatcher, watch_agy_session, watch_file, watch_opencode_session};

use super::Generating;
use super::tail::Tail;
use crate::timing::TAIL_DEBOUNCE;
use crate::util::lock;

/// Follows one open transcript until dropped.
pub struct Follower {
    _watch: FileWatcher,
    stopped: Arc<AtomicBool>,
    wake: Sender<()>,
    /// A refresh schedules a follow-up read even if a write wakes the thread first.
    again: Arc<Mutex<Option<Instant>>>,
}

impl Follower {
    /// Follows `tail`, calling `sink` with each delta, oldest first, until `sink` answers false or the Follower drops;
    /// `generating` says at each step what the tail does with what its CLI is still writing (`Tail::step`). A step that
    /// fails (the file mid-replace) is skipped; the next write tries again.
    pub fn start(
        mut tail: Tail,
        generating: impl Fn() -> Generating + Send + 'static,
        mut sink: impl FnMut(TranscriptDelta) -> bool + Send + 'static,
    ) -> Result<Follower, String> {
        let (tx, rx) = channel();
        let wake = tx.clone();
        // A write that landed while the session rendered raised no event: the first read happens at once.
        let _ = tx.send(());
        let watched = match tail.provider() {
            // A Codex rollout, like Claude's file, only grows.
            Provider::Claude | Provider::Codex => watch_file(tail.path(), tx).map(|watch| (watch, None)),
            Provider::Agy => watch_agy_session(tail.path(), tx).map(|(watch, logs)| (watch, Some(logs))),
            Provider::OpenCode => watch_opencode_session(tail.path(), tx).map(|watch| (watch, None)),
        };
        let (watch, mut logs) = watched.map_err(|e| format!("{e:#}"))?;
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&stopped);
        let again = Arc::new(Mutex::new(None));
        let due = Arc::clone(&again);
        std::thread::Builder::new()
            .name("ccm-tail".to_owned())
            .spawn(move || {
                while next_change(&rx, &due) {
                    // `agy` makes the way down to its export as the session runs; each wake watches the deepest so far.
                    if let Some(logs) = &mut logs {
                        logs.watch();
                    }
                    let Ok(Some(delta)) = tail.step(generating()) else { continue };
                    if stop.load(Ordering::Acquire) || !sink(delta) {
                        return;
                    }
                }
            })
            .map_err(|e| format!("could not start the live tail: {e}"))?;
        Ok(Follower { _watch: watch, stopped, wake, again })
    }

    /// Steps the tail now, as a write would, and once more `then` later: what it shows changed without a write the
    /// watcher sees (the render's `Generating` moved), or agy writes the last rows of a stopped turn just after, to a WAL
    /// FSEvents may not report.
    pub fn refresh(&self, then: Duration) {
        *lock(&self.again) = Some(Instant::now() + then);
        self.wake.send(()).ok();
    }
}

impl Drop for Follower {
    /// A delta the thread is already stepping is never handed on.
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

/// Waits for a wake, or for the read a `refresh` asked for once it is `due`, then swallows the burst a wake starts for
/// `TAIL_DEBOUNCE`; false once the watcher is gone.
fn next_change(rx: &Receiver<()>, due: &Mutex<Option<Instant>>) -> bool {
    // Read out first: the guard must not be held while the thread blocks, or `refresh` could never set it.
    let due_at = *lock(due);
    let woke = match due_at {
        Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
        None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
    };
    match woke {
        Ok(()) => {}
        Err(RecvTimeoutError::Timeout) => {
            retire_timeout(due, due_at);
            return true;
        }
        Err(RecvTimeoutError::Disconnected) => return false,
    }
    let settled = Instant::now() + TAIL_DEBOUNCE;
    loop {
        match rx.recv_timeout(settled.saturating_duration_since(Instant::now())) {
            Ok(()) => {}
            Err(RecvTimeoutError::Timeout) => return true,
            Err(RecvTimeoutError::Disconnected) => return false,
        }
    }
}

fn retire_timeout(due: &Mutex<Option<Instant>>, observed: Option<Instant>) {
    let mut current = lock(due);
    if *current == observed {
        *current = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_during_timeout_keeps_its_follow_up_read() {
        let (wake, rx) = channel();
        let replacement = Instant::now();
        let due = Mutex::new(Some(replacement - Duration::from_millis(1)));
        let observed = *lock(&due);
        assert_eq!(rx.recv_timeout(Duration::ZERO), Err(RecvTimeoutError::Timeout));

        // Refresh between the receive timing out and the follower reacquiring the lock.
        *lock(&due) = Some(replacement);
        assert!(wake.send(()).is_ok());
        retire_timeout(&due, observed);
        assert_eq!(*lock(&due), Some(replacement), "a timeout may only clear the deadline it waited for");

        assert!(next_change(&rx, &due), "refresh wakes the follower");
        assert_eq!(*lock(&due), Some(replacement));
        assert!(next_change(&rx, &due), "the follow-up read fires without another wake");
        assert_eq!(*lock(&due), None);
    }
}
