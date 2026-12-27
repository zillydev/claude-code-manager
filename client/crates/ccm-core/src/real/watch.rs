//! What the backend learns from the host manager's own events, read without calling back into `Hosts` (its sink runs
//! under the hosts' lock): the latest `Activity`, when each host stopped
//! (an unfinished turn its file kept is not running after), the sessions `NewSession` minted (the status file names a
//! hosted session discovery has not listed yet), and a wake for the poller.

use std::collections::BTreeMap;
use std::sync::mpsc::Sender;
use std::sync::{Mutex, MutexGuard};

use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::chat::{ChatEvent, HostPhase};
use ccm_domain::{Event, SessionId};

use crate::hosts::Clock;
use crate::util::lock;

/// What the poller wakes for.
pub(super) enum Wake {
    /// Something it shows changed: look now.
    Poke,
    Stop,
}

pub(super) struct HostWatch {
    seen: Mutex<Seen>,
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
        HostWatch { seen: Mutex::default(), poller: Mutex::new(poller), clock }
    }

    fn lock(&self) -> MutexGuard<'_, Seen> {
        lock(&self.seen)
    }

    /// Notes what `events` say about hosts; a changed activity list wakes the poller, and a session a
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
}

/// The open windows as the status file's read tracking needs them: the session each shows, whether it is at that
/// session's bottom, and which one has focus. Only a session the focused window shows the bottom of is being read.
/// Window numbers are the hosts' router's, read with each host's home window.
#[derive(Default)]
pub(super) struct Windows {
    shows: BTreeMap<String, Shown>,
    focused: Option<String>,
    /// The desktop never sends `WindowReading`: what its focused window shows is being read.
    pub(super) reads_on_focus: bool,
}

struct Shown {
    session: SessionId,
    at_bottom: bool,
}

impl Windows {
    pub(super) fn rekey(&mut self, from: &SessionId, to: &SessionId) {
        for shown in self.shows.values_mut().filter(|s| s.session == *from) {
            shown.session = to.clone();
        }
    }

    /// The session being read.
    pub(super) fn read(&self) -> Option<&SessionId> {
        let shown = self.shows.get(self.focused.as_ref()?)?;
        (shown.at_bottom || self.reads_on_focus).then_some(&shown.session)
    }

    /// Applies a window command; the session it says was read, and up to when.
    pub(super) fn apply(&mut self, command: &ccm_domain::Command) -> Option<(SessionId, i64)> {
        use ccm_domain::Command;
        match command {
            Command::WindowShows { key, session: Some(session) } => {
                self.shows.insert(key.clone(), Shown { session: session.clone(), at_bottom: false });
            }
            Command::WindowReading { key, session, at_bottom, seen_ms } => {
                // A report the window's next `WindowShows` or a rekey overtook says nothing of what it shows now.
                let shown = self.shows.get_mut(key).filter(|s| s.session == *session)?;
                shown.at_bottom = *at_bottom;
                return Some((session.clone(), *seen_ms));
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
        None
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use ccm_domain::backend::chat::{ChatEnvelope, RunState};

    use super::*;
    use crate::hosts::wall_clock;

    #[test]
    fn only_the_bottom_of_what_a_focused_window_shows_is_read() {
        use ccm_domain::Command;
        let sid = |id: &str| SessionId::new(id).unwrap_or_else(|e| panic!("{e}"));
        let (key, a, b) = ("main#1".to_owned(), sid("a"), sid("b"));
        let shows = |s: &SessionId| Command::WindowShows { key: key.clone(), session: Some(s.clone()) };
        let reading = |s: &SessionId, at_bottom| Command::WindowReading { key: key.clone(), session: s.clone(), at_bottom, seen_ms: 7 };
        let mut windows = Windows::default();
        windows.apply(&Command::WindowFocused { key: key.clone() });
        windows.apply(&shows(&a));
        assert_eq!(windows.read(), None, "nothing is read before the window says it landed at the bottom");
        assert_eq!(windows.apply(&reading(&a, true)), Some((a.clone(), 7)));
        assert_eq!(windows.read(), Some(&a));
        windows.apply(&Command::WindowBlurred { key: key.clone() });
        assert_eq!(windows.read(), None);
        windows.apply(&Command::WindowFocused { key: key.clone() });
        assert_eq!(windows.read(), Some(&a), "still at the bottom when focus comes back");
        windows.apply(&shows(&b));
        assert_eq!(windows.read(), None, "A's bottom says nothing of B");
        assert_eq!(windows.apply(&reading(&a, true)), None, "a late report of A leaves B alone");
        assert_eq!(windows.read(), None);
        windows.apply(&reading(&b, true));
        windows.rekey(&b, &a);
        assert_eq!(windows.read(), Some(&a), "a rekeyed session stays read");
        windows.apply(&reading(&a, false));
        assert_eq!(windows.read(), None, "scrolled up");
        windows.reads_on_focus = true;
        assert_eq!(windows.read(), Some(&a), "a desktop that reports no scroll reads by focus");
    }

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
