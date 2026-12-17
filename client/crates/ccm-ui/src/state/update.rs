//! The installed update every window shows: the host's last answer, the build whose sidebar notice the user dismissed,
//! a restart that failed to start, and a restart in flight, which lets quit skip the busy-session dialog.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ccm_domain::SessionKey;
use rune::Tx;

use super::State;
use crate::update::{BuildIdentity, UpdateHost, UpdateState, relaunch_args};

/// A watching host is asked again this often; it throttles its own disk reads to the same pace.
const RECHECK: Duration = Duration::from_secs(2);

/// What the views read of the update.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Update {
    /// The host's answer, with a failed restart over the `Ready` it was for.
    pub state: UpdateState,
    host: UpdateState,
    failure: Option<(BuildIdentity, String)>,
    dismissed: Option<(String, String)>,
    restarting: bool,
    version: u64,
}

/// What holds Settings → About's Restart back, or what stopped the last one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holdup<'a> {
    /// Running turns block the build; Restart waits.
    Blocked(&'a str),
    /// The last restart failed; Restart tries again.
    Failed(&'a str),
}

fn ids(target: &BuildIdentity) -> (String, String) {
    (target.build.clone(), target.commit.clone())
}

impl Update {
    /// What the sidebar footer shows: nothing while current, or once its build's notice was dismissed.
    pub fn notice(&self) -> Option<&UpdateState> {
        match &self.state {
            UpdateState::Current => None,
            UpdateState::Ready { target, .. } | UpdateState::Failed { target, .. } if self.dismissed == Some(ids(target)) => None,
            state => Some(state),
        }
    }

    /// The build Settings → About offers whatever the sidebar shows, and what holds its Restart back.
    pub fn offered(&self) -> Option<(&BuildIdentity, Option<Holdup<'_>>)> {
        match &self.state {
            UpdateState::Ready { target, blocked_reason } => Some((target, blocked_reason.as_deref().map(Holdup::Blocked))),
            UpdateState::Failed { target, reason } => Some((target, Some(Holdup::Failed(reason)))),
            UpdateState::Current | UpdateState::Restarting => None,
        }
    }

    fn target(&self) -> Option<BuildIdentity> {
        self.offered().map(|(target, _)| target.clone())
    }

    /// Recomputes `state` and counts the change; false when nothing moved.
    fn settle(&mut self) -> bool {
        let state = match (&self.host, &self.failure) {
            _ if self.restarting => UpdateState::Restarting,
            (UpdateState::Ready { target, .. }, Some((failed, reason))) if target == failed => {
                UpdateState::Failed { target: target.clone(), reason: reason.clone() }
            }
            (host, _) => host.clone(),
        };
        if state == self.state {
            return false;
        }
        self.state = state;
        self.version += 1;
        true
    }
}

pub(crate) struct Updates {
    host: Arc<dyn UpdateHost>,
    /// The host watches an installed bundle, so windows ask it again on a timer.
    watching: bool,
    seen: Mutex<Update>,
}

impl Updates {
    pub(crate) fn new(host: Arc<dyn UpdateHost>) -> Updates {
        let watching = host.running().is_some();
        Updates { host, watching, seen: Mutex::default() }
    }

    fn edit<R>(&self, f: impl FnOnce(&mut Update) -> R) -> R {
        f(&mut self.seen.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn host(&self) -> &dyn UpdateHost {
        self.host.as_ref()
    }

    pub(crate) fn snapshot(&self) -> Update {
        self.edit(|u| u.clone())
    }

    pub(crate) fn version(&self) -> u64 {
        self.edit(|u| u.version)
    }

    /// Asks the host (at once when `force`); true when what the windows show moved.
    pub(crate) fn poll(&self, force: bool) -> bool {
        if self.edit(|u| u.restarting) {
            return false;
        }
        let host = if force { self.host.force_poll() } else { self.host.poll() };
        self.edit(|u| {
            if u.failure.as_ref().is_some_and(|(failed, _)| !matches!(&host, UpdateState::Ready { target, .. } if target == failed)) {
                u.failure = None;
            }
            u.host = host;
            u.settle()
        })
    }

    pub(crate) fn dismiss(&self) {
        self.edit(|u| {
            u.dismissed = u.target().as_ref().map(ids);
            u.version += 1;
        });
    }

    pub(crate) fn dismiss_failure(&self) {
        self.host.dismiss_failure();
        self.dismiss();
        self.edit(|u| u.failure = None);
        self.poll(true);
    }

    /// Starts the handoff to the installed build; `Err` shows the update as failed, in the sidebar too. A failed one's
    /// receipt stays: with it gone, a host running the installed build would report Current and refuse the retry.
    pub(crate) fn restart(&self, args: &[String]) -> Result<(), String> {
        let Some(target) = self.edit(|u| u.target()) else { return Err("No update is ready.".into()) };
        let result = self.host.begin_restart(args);
        self.edit(|u| {
            match &result {
                Ok(()) => u.restarting = true,
                Err(reason) => {
                    if !matches!(&u.host, UpdateState::Ready { target: ready, .. } if *ready == target) {
                        u.host = UpdateState::Ready { target: target.clone(), blocked_reason: None };
                    }
                    u.failure = Some((target, reason.clone()));
                    u.dismissed = None;
                }
            }
            u.settle();
        });
        result
    }
}

impl State {
    pub fn update(&self) -> &Update {
        &self.update
    }

    /// The build this app runs, when it runs from an installed bundle.
    pub fn running_build(&self) -> Option<BuildIdentity> {
        self.shared.updates().host().running()
    }

    pub fn is_restarting_for_update(&self) -> bool {
        self.update.restarting
    }

    /// Restarts into the installed build, reopening this window's session; a refused start shows why and keeps the app.
    pub fn restart_for_update(&mut self, tx: &mut Tx) {
        let args = self.active.as_ref().map(|id| {
            let machine = self.data.machine_of(id);
            relaunch_args(&SessionKey { machine, id: id.clone() })
        });
        let started = self.shared.updates().restart(&args.unwrap_or_default());
        self.shared.update_moved(&self.key);
        self.update = self.shared.updates().snapshot();
        if started.is_ok() {
            tx.quit();
        }
    }

    pub fn dismiss_update_pill(&mut self) {
        self.shared.updates().dismiss();
        self.shared.update_moved(&self.key);
        self.update = self.shared.updates().snapshot();
    }

    pub fn dismiss_update_failure(&mut self) {
        self.shared.updates().dismiss_failure();
        self.shared.update_moved(&self.key);
        self.update = self.shared.updates().snapshot();
    }

    /// `poll`'s part: the host's answer, asked again on a timer while it watches a bundle.
    pub(super) fn follow_update(&mut self, force: bool, tx: &mut Tx) -> bool {
        let updates = self.shared.updates();
        if updates.poll(force) {
            self.shared.update_moved(&self.key);
        }
        if updates.watching && !self.update.restarting {
            tx.wake_after(RECHECK);
        }
        if updates.version() == self.update.version {
            return false;
        }
        self.update = updates.snapshot();
        true
    }
}
