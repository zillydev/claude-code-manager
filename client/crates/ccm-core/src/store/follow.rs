//! A live tail on a thread of its own: core's watcher wakes it, it lets the burst settle, steps the `Tail` and hands
//! the delta on. Dropping the `Follower` drops the watcher, whose sender was the thread's last, so the thread ends.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Instant;

use ccm_domain::backend::transcript::TranscriptDelta;
use claude_code_manager_core::store::watcher::{FileWatcher, watch_agy_session, watch_file};

use super::tail::Tail;
use crate::timing::TAIL_DEBOUNCE;

/// Follows one open transcript until dropped.
pub struct Follower {
    _watch: FileWatcher,
    stopped: Arc<AtomicBool>,
}

impl Follower {
    /// Follows `tail`, calling `sink` with each delta, oldest first, until `sink` answers false or the Follower drops.
    /// A step that fails (the file mid-replace) is skipped; the next write tries again.
    pub fn start(mut tail: Tail, mut sink: impl FnMut(TranscriptDelta) -> bool + Send + 'static) -> Result<Follower, String> {
        let (tx, rx) = channel();
        // A write that landed while the session rendered raised no event: the first read happens at once.
        let _ = tx.send(());
        let (watch, mut logs) = match &tail {
            Tail::Claude(t) => (watch_file(&t.path, tx).map_err(|e| format!("{e:#}"))?, None),
            Tail::Agy(t) => {
                let (watch, logs) = watch_agy_session(&t.db, tx).map_err(|e| format!("{e:#}"))?;
                (watch, Some(logs))
            }
        };
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&stopped);
        std::thread::Builder::new()
            .name("ccm-tail".to_owned())
            .spawn(move || {
                while next_change(&rx) {
                    // `agy` makes the way down to its export as the session runs; each wake watches the deepest so far.
                    if let Some(logs) = &mut logs {
                        logs.watch();
                    }
                    let Ok(Some(delta)) = tail.step() else { continue };
                    if stop.load(Ordering::Acquire) || !sink(delta) {
                        return;
                    }
                }
            })
            .map_err(|e| format!("could not start the live tail: {e}"))?;
        Ok(Follower { _watch: watch, stopped })
    }
}

impl Drop for Follower {
    /// A delta the thread is already stepping is never handed on.
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}

/// Waits for a wake, then swallows the burst it starts for `TAIL_DEBOUNCE`; false once the watcher is gone.
fn next_change(rx: &Receiver<()>) -> bool {
    if rx.recv().is_err() {
        return false;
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
