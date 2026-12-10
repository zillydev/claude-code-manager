//! What the backend learns from the host manager's own events, read without calling back into `Hosts` (its sink runs
//! under the hosts' lock): the latest `Activity` (a delete awaits a closed host's end on it), when each host stopped
//! (an unfinished turn its file kept is not running after), the sessions `NewSession` minted (the status file names a
//! hosted session discovery has not listed yet), and a wake for the poller.

use std::collections::BTreeMap;
use std::sync::mpsc::Sender;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Instant;

use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::chat::{ChatEvent, HostPhase};
use ccm_domain::{Event, SessionId};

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
    /// The folder `NewSession` gave each session it minted.
    created: BTreeMap<SessionId, String>,
}

impl HostWatch {
    pub(super) fn new(poller: Sender<Wake>, clock: Clock) -> HostWatch {
        HostWatch { seen: Mutex::default(), changed: Condvar::new(), poller: Mutex::new(poller), clock }
    }

    fn lock(&self) -> MutexGuard<'_, Seen> {
        lock(&self.seen)
    }

    /// Notes what `events` say about hosts; a changed activity list wakes the poller and every waiter, and a session a
    /// CLI named wakes the poller, so the list reads the name at once rather than at its next poll.
    pub(super) fn observe(&self, events: &[Event]) {
        let mut seen = self.lock();
        let (mut changed, mut named) = (false, false);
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
                Event::SessionCreated { session, cwd, .. } => {
                    seen.created.insert(session.clone(), cwd.clone());
                }
                Event::Chat(envelope) if matches!(envelope.event, ChatEvent::Named { .. }) => named = true,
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
        }
        if changed || named {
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

    /// The folder `NewSession` gave `session`.
    pub(super) fn created(&self, session: &SessionId) -> Option<String> {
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

/// The open windows as the status file's read tracking needs them: the session each shows, and which one has focus.
/// Only the focused window's session is being read: one behind another app or on another Space is not. Window numbers
/// are the hosts' router's, read with each host's home window.
#[derive(Default)]
pub(super) struct Windows {
    shows: BTreeMap<String, SessionId>,
    focused: Option<String>,
}

impl Windows {
    /// The session the focused window shows.
    pub(super) fn read(&self) -> Option<&SessionId> {
        self.shows.get(self.focused.as_ref()?)
    }

    /// Applies a window command; the sessions read until now: the one read before it and the one read after.
    pub(super) fn apply(&mut self, command: &ccm_domain::Command) -> Vec<SessionId> {
        use ccm_domain::Command;
        let before = self.read().cloned();
        match command {
            Command::WindowShows { key, session: Some(session) } => {
                self.shows.insert(key.clone(), session.clone());
            }
            Command::WindowShows { key, session: None } => {
                self.shows.remove(key);
            }
            Command::WindowClosed { key } => {
                self.shows.remove(key);
                self.focused.take_if(|f| f == key);
            }
            Command::WindowFocused { key } => self.focused = Some(key.clone()),
            Command::WindowBlurred { key } => {
                self.focused.take_if(|f| f == key);
            }
            _ => {}
        }
        before.into_iter().chain(self.read().cloned()).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use ccm_domain::backend::chat::{ChatEnvelope, RunState};

    use super::*;
    use crate::hosts::wall_clock;

    #[test]
    fn a_session_its_cli_named_wakes_the_poller_and_another_chat_event_does_not() {
        let (tx, rx) = mpsc::channel();
        let watch = HostWatch::new(tx, wall_clock());
        let session = SessionId::new("01a26000-0000-7000-8000-00000000c0de").unwrap_or_else(|e| panic!("{e}"));
        let chat = |event| Event::Chat(ChatEnvelope { session: session.clone(), host: 1, seq: 1, event });
        watch.observe(&[chat(ChatEvent::Run { run: RunState::Running })]);
        assert!(rx.try_recv().is_err(), "the list has nothing new to read");
        watch.observe(&[chat(ChatEvent::Named { name: "Snapshot wait fix".into() })]);
        assert!(matches!(rx.try_recv(), Ok(Wake::Poke)), "the list reads session_index.jsonl at once");
    }
}
