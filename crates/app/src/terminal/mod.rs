//! Hosting a session's CLI: what to run and where to find it ([`launch`]), a terminal under a PTY ([`pty`]), the
//! app-wide pool of hosts ([`pool`]), and stopping and releasing them ([`teardown`]).

mod launch;
mod pool;
mod pty;
mod teardown;

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Manager};

pub use launch::{claude_launch, terminal_launch, Entrypoint, Launch};
pub(crate) use launch::{find_program, is_executable, login_path, terminal_entry};
pub use pool::{is_pending, open_decision, Host, Hosted, OpenDecision, Rekey, TerminalState};
pub use pty::{spawn_terminal, Spawn};
pub(crate) use teardown::kill_group;
pub use teardown::{announce_closing, release, teardown, PoolReleased, TeardownBarrier, CLOSE_GRACE};

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Wakes the poller ahead of its 3 s tick: a spawn, a bind, a state report or an exit changes a row now.
pub struct PollerWake(Mutex<Sender<()>>);

impl PollerWake {
    pub fn new() -> (PollerWake, Receiver<()>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (PollerWake(Mutex::new(tx)), rx)
    }

    /// Block until a wake or `tick`, then let a burst of wakes settle into one poll.
    pub fn wait(rx: &Receiver<()>, tick: Duration) {
        match rx.recv_timeout(tick) {
            Ok(()) => {
                std::thread::sleep(Duration::from_millis(50));
                while rx.try_recv().is_ok() {}
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => std::thread::sleep(tick),
        }
    }
}

pub fn wake_poller(app: &AppHandle) {
    if let Some(w) = app.try_state::<PollerWake>() {
        if let Ok(tx) = w.0.lock() {
            let _ = tx.send(());
        }
    }
}

#[cfg(test)]
pub(crate) use launch::find_claude;
#[cfg(test)]
mod test_hosts;
