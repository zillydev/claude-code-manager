//! When the daemon ends on its own, and whether the sessions it still hosts end with it or wait for the next one.

use super::{Daemon, Index};
use crate::daemon::endpoint::Lost;
use crate::machine::Millis;

/// How often a daemon checks that clients still find its socket, which nothing tells it.
pub(super) const LOOK_MS: Millis = 5_000;

/// How long a folder has to follow its socket file: deleting the folder can take that file first.
const SETTLE_MS: Millis = 500;

impl Daemon {
    /// Whether no client can reach this daemon again, whatever it still hosts.
    pub(super) fn unreachable(&mut self) -> bool {
        let now = self.clock.now();
        if now < self.look_at {
            return false;
        }
        let lost = self.listening.as_ref().and_then(|(at, _)| at.lost());
        self.settling = lost == Some(Lost::Socket) && !self.settling && self.hosting();
        let next = if self.settling { SETTLE_MS } else { LOOK_MS };
        self.look_at = now.saturating_add(next);
        if !self.settling {
            self.lost = lost;
        }
        self.lost.is_some()
    }

    fn hosting(&self) -> bool {
        self.machine.sessions().any(|s| s.warm())
    }

    /// Why what runs here cannot outlive this daemon for the next one to take over.
    pub(super) fn leavable(&self) -> Result<(), String> {
        let mut sessions = self.machine.sessions();
        if !sessions.all(|s| !s.warm() || s.shim_pid.is_some()) {
            return Err("this daemon has in-process sessions".into());
        }
        if !self.host.engine.hosts().activity().is_empty() || crate::scheduler::live(&self.cfg) {
            crate::service::check_reload(&self.cfg, Some(std::process::id()))?;
        }
        Ok(())
    }

    /// Whether the next daemon can take over what a lost socket cut off. The folders are checked last, as they stand now.
    fn adoptable(&self) -> bool {
        if self.lost != Some(Lost::Socket) || !self.hosting() {
            return false;
        }
        if let Err(why) = self.leavable() {
            eprintln!("ccm-orch: ending the live sessions with the lost socket: {why}");
            return false;
        }
        self.held.current()
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        self.scheduler.stop();
        if let Some((endpoint, accepting)) = self.listening.take() {
            endpoint.stop();
            accepting
                .join()
                .map_err(|_| "the accept thread panicked".to_owned())?;
            endpoint.remove();
        }
        if self.reload.is_some() || self.adoptable() {
            self.handoff(self.reload);
            return self.outcome();
        }
        self.host.shutdown();
        if self.held.owns_state() {
            self.journal
                .write_index(&Index {
                    pid: std::process::id(),
                    sessions: Vec::new(),
                })
                .ok();
        }
        // Replies still owed (a watch) end with the daemon.
        self.replies.clear();
        self.outcome()
    }

    /// A service manager restarts only a daemon that failed, so a persistent one that lost its socket says it did.
    fn outcome(&self) -> Result<(), String> {
        if self.lost.is_some() && self.cfg.timers.persist {
            return Err(format!(
                "the daemon's socket {} is gone",
                self.cfg.socket().display()
            ));
        }
        Ok(())
    }
}
