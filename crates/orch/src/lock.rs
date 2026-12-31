//! A daemon owns its socket and journal exclusively. Its per-session locks are shared with the app.

use std::os::unix::fs::MetadataExt;
use std::path::Path;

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

pub(crate) const RUNTIME_HELD: &str = "another daemon already serves ";
const STATE_OWNER: &str = "the ccm session daemon's state directory";

pub(crate) struct DaemonLocks {
    // Drop in this order so await_exit only wakes once a replacement can take the journal.
    state: Option<SessionLock>,
    runtime: SessionLock,
}

impl DaemonLocks {
    /// Whether the state dir is still this daemon's to write: one made again since can be its successor's.
    pub fn owns_state(&self) -> bool {
        self.state.as_ref().unwrap_or(&self.runtime).current()
    }

    /// `owns_state`, and the runtime dir too.
    pub fn current(&self) -> bool {
        self.owns_state() && self.runtime.current()
    }
}

fn runtime(cfg: &OrchConfig) -> LockDir {
    LockDir {
        dir: cfg.runtime_dir.clone(),
        owner: OWNER.to_owned(),
    }
}

/// Keep competing launchers from filling the empty socket with an older executable during a swap.
pub(crate) fn replacing(cfg: &OrchConfig) -> Result<SessionLock, String> {
    runtime(cfg)
        .acquire("reload")
        .map_err(|err| err.to_string())
}

pub(crate) fn replacing_now(cfg: &OrchConfig) -> bool {
    runtime(cfg).holder("reload").is_some()
}

pub(crate) fn daemon_identity(cfg: &OrchConfig) -> Option<(i32, u64)> {
    // A shared flock probe could refuse the very daemon whose startup we are waiting for.
    let text = std::fs::read_to_string(runtime(cfg).path("daemon")).ok()?;
    let pid = text.split_whitespace().next()?.parse().ok()?;
    Some((pid, ccm_core::process::process_started(pid)?))
}

fn identity(dir: &Path) -> Result<(u64, u64), String> {
    let meta = dir
        .metadata()
        .map_err(|e| format!("could not inspect {}: {e}", dir.display()))?;
    Ok((meta.dev(), meta.ino()))
}

pub(crate) fn daemon(cfg: &OrchConfig) -> Result<DaemonLocks, String> {
    let runtime = runtime(cfg).acquire("daemon").map_err(|err| match err {
        LockError::Held {
            holder: Some(h), ..
        } if h.owner == STATE_OWNER => format!(
            "{} is another daemon's CCM_ORCH_STATE_DIR. Set CCM_ORCH_RUNTIME_DIR to a separate directory",
            cfg.runtime_dir.display()
        ),
        LockError::Held { .. } => format!("{RUNTIME_HELD}{}", cfg.runtime_dir.display()),
        LockError::Io(e) => format!("could not lock {}: {e}", cfg.runtime_dir.display()),
    })?;
    let dir = &cfg.state_dir;
    ccm_core::persist::private_dir(dir)
        .map_err(|e| format!("could not make {}: {e}", dir.display()))?;
    let state = if identity(dir)? == identity(&cfg.runtime_dir)? {
        None
    } else {
        let locks = LockDir {
            dir: dir.clone(),
            owner: STATE_OWNER.to_owned(),
        };
        Some(locks.acquire("daemon").map_err(|err| match err {
            LockError::Held { .. } => format!(
                "another daemon is using {}. Set CCM_ORCH_STATE_DIR to a separate directory or wait for that daemon to exit",
                dir.display()
            ),
            LockError::Io(e) => format!("could not lock CCM_ORCH_STATE_DIR {}: {e}", dir.display()),
        })?)
    };
    Ok(DaemonLocks { state, runtime })
}

/// Blocks until this runtime dir's daemon has exited (its lock freed), up to `timeout`; whether it did. The wait is
/// a blocking flock on a thread of its own, so it ends the moment the daemon's process does.
pub fn await_exit(cfg: &OrchConfig, timeout: std::time::Duration) -> bool {
    let path = runtime(cfg).path("daemon");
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
