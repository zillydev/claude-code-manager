//! What the backend learns from the host manager's own events, read without calling back into `Hosts` (its sink runs
//! under the hosts' lock): the latest `Activity` (a delete awaits a closed host's end on it), when each host stopped
//! (an unfinished turn its file kept is not running after), the sessions `NewSession` minted (the status file names a
//! hosted session discovery has not listed yet), and a wake for the poller.

use std::collections::BTreeMap;
use std::sync::mpsc::Sender;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Instant;

use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::chat::HostPhase;
use ccm_domain::{Event, Provider, SessionId};

use crate::hosts::Clock;
use crate::util::{lock, wait};

/// What the poller wakes for.
pub(super) enum Wake {
    /// Something it shows changed: look now.
    Poke,
    Stop,
}

pub(super) struct HostWatch {
    seen: Mutex<Seen>,
    changed: Condvar,
    poller: Mutex<Sender<Wake>>,
    clock: Clock,
}

#[derive(Default)]
struct Seen {
    activity: Vec<SessionActivity>,
    /// When each session's host last stopped running, epoch milliseconds.
    exited: BTreeMap<SessionId, i64>,
    created: BTreeMap<SessionId, (Provider, String)>,
}

impl HostWatch {
    pub(super) fn new(poller: Sender<Wake>, clock: Clock) -> HostWatch {
        HostWatch { seen: Mutex::default(), changed: Condvar::new(), poller: Mutex::new(poller), clock }
    }

    fn lock(&self) -> MutexGuard<'_, Seen> {
        lock(&self.seen)
    }

    /// Notes what `events` say about hosts; a changed activity list wakes the poller and every waiter.
    pub(super) fn observe(&self, events: &[Event]) {
        let mut seen = self.lock();
        let mut changed = false;
        for event in events {
            match event {
                Event::Activity(activity) => {
                    let live = |list: &[SessionActivity], s: &SessionId| {
                        list.iter().any(|a| a.session == *s && !matches!(a.phase, HostPhase::None | HostPhase::Exited))
                    };
                    let stopped: Vec<SessionId> = seen
                        .activity
                        .iter()
                        .filter(|a| live(&seen.activity, &a.session) && !live(activity, &a.session))
                        .map(|a| a.session.clone())
                        .collect();
                    let now = (self.clock)();
                    seen.exited.extend(stopped.into_iter().map(|s| (s, now)));
                    seen.activity.clone_from(activity);
                    changed = true;
                }
                Event::SessionCreated { session, provider, cwd, .. } => {
                    seen.created.insert(session.clone(), (*provider, cwd.clone()));
                }
                Event::SessionRekeyed { from, to } => {
                    if let Some(made) = seen.created.remove(from) {
                        seen.created.insert(to.clone(), made);
                    }
                }
                _ => {}
            }
        }
        drop(seen);
        if changed {
            self.changed.notify_all();
            self.wake(Wake::Poke);
        }
    }

    pub(super) fn wake(&self, wake: Wake) {
        lock(&self.poller).send(wake).ok();
    }

    /// When each session's host last stopped running, epoch milliseconds.
    pub(super) fn exits(&self) -> BTreeMap<SessionId, i64> {
        self.lock().exited.clone()
    }

    /// The provider and folder `NewSession` gave `session`.
    pub(super) fn created(&self, session: &SessionId) -> Option<(Provider, String)> {
        self.lock().created.get(session).cloned()
    }

    /// Waits until no host of `sessions` is listed or `deadline` passes; those still listed then.
    pub(super) fn wait_gone(&self, sessions: &[SessionId], deadline: Instant) -> Vec<SessionId> {
        let mut seen = self.lock();
        loop {
            let left: Vec<SessionId> = sessions.iter().filter(|s| seen.activity.iter().any(|a| &a.session == *s)).cloned().collect();
            let rest = deadline.saturating_duration_since(Instant::now());
            if left.is_empty() || rest.is_zero() {
                return left;
            }
            seen = wait(&self.changed, seen, rest);
        }
    }
}

/// The open windows as the status file needs them: each one's OS window number and the session it shows.
#[derive(Default)]
pub(super) struct Windows {
    pub(super) numbers: BTreeMap<String, i64>,
    pub(super) shows: BTreeMap<String, SessionId>,
}

impl Windows {
    /// Applies a window command; the sessions whose showing it started or ended (each is looked at until then).
    pub(super) fn apply(&mut self, command: &ccm_domain::Command) -> Vec<SessionId> {
        use ccm_domain::Command;
        match command {
            Command::WindowOpened { key, window_number } => {
                if let Some(number) = window_number {
                    self.numbers.insert(key.clone(), *number);
                }
                Vec::new()
            }
            Command::WindowShows { key, session } => {
                let before = match session {
                    Some(session) => self.shows.insert(key.clone(), session.clone()),
                    None => self.shows.remove(key),
                };
                before.into_iter().chain(session.clone()).collect()
            }
            Command::WindowClosed { key } => {
                self.numbers.remove(key);
                self.shows.remove(key).into_iter().collect()
            }
            _ => Vec::new(),
        }
    }
}
