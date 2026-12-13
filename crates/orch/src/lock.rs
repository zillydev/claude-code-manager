//! The daemon's two locks, both ccm-core's `session_lock`: one daemon per runtime dir (`<run>/daemon.lock`, taken
//! before the socket is bound, so two clients starting a daemon at once leave one), and the per-session locks it
//! shares with the app (`<config>/locks`), so no session ever has two live CLIs.

use ccm_core::session_lock::{LockDir, LockError, SessionLock};

use crate::config::OrchConfig;

/// How the app's refusal names a session this daemon hosts.
pub const OWNER: &str = "the ccm session daemon (`ccm session close <id>` frees it)";

/// The per-session locks, shared with the app.
pub fn sessions(cfg: &OrchConfig) -> LockDir {
    LockDir {
        dir: ccm_core::persist::ConfigDir::new(&cfg.config_dir).locks_dir(),
        owner: OWNER.to_owned(),
    }
}

/// This runtime dir's one daemon: held for the daemon's life, free again the moment its process ends.
pub fn daemon(cfg: &OrchConfig) -> Result<SessionLock, LockError> {
    LockDir {
        dir: cfg.runtime_dir.clone(),
        owner: OWNER.to_owned(),
    }
    .acquire("daemon")
}

/// Blocks until this runtime dir's daemon has exited (its lock freed), up to `timeout`; whether it did. The wait is
/// a blocking flock on a thread of its own, so it ends the moment the daemon's process does.
pub fn await_exit(cfg: &OrchConfig, timeout: std::time::Duration) -> bool {
    let path = LockDir {
        dir: cfg.runtime_dir.clone(),
        owner: OWNER.to_owned(),
    }
    .path("daemon");
    let Ok(file) = std::fs::File::open(&path) else {
        return true;
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let waiting = std::thread::Builder::new()
        .name("ccm-orch-await-exit".into())
        .spawn(move || {
            use std::os::fd::AsRawFd;
            // SAFETY: a blocking shared flock(2) on a descriptor `file` owns for the call; it touches no memory of ours.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH) };
            tx.send(rc == 0).ok();
        });
    waiting.is_ok() && rx.recv_timeout(timeout).unwrap_or(false)
}
