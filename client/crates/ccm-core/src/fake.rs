//! `FakeBackend`: deterministic in-memory scenarios for views, L3 tests and `--fake-scenario` runs.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use ccm_domain::{SessionId, SessionRow, SessionState};

use crate::outbox::Outbox;
use crate::{Backend, Command, Event, Waker};

/// Every scenario `FakeBackend::scenario` knows. `idle`: three idle sessions. `busy`: the same with the
/// first one running, so a window hosting it refuses to close.
pub const SCENARIOS: [&str; 2] = ["idle", "busy"];

/// The ids the scenarios list, in order.
pub const SESSION_IDS: [&str; 3] =
    ["0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10", "5f0d9a64-2c1b-4f53-8a77-0c6e3d1b9e21", "9a1e7b30-4d2c-4b8e-b5f6-7e8d9c0a1b32"];

const TITLES: [(&str, &str); 3] =
    [("Fix the flaky login test", "web-app"), ("Add dark mode to settings", "web-app"), ("Profile the discovery cache", "core")];

/// What `Backend::shutdown` prints on stderr, so a binary run shows its quit hook reached the backend.
pub const SHUTDOWN_MARK: &str = "ccm-core: fake backend shut down";

pub struct FakeBackend {
    rows: Vec<SessionRow>,
    sent: Mutex<Vec<Command>>,
    shut_down: AtomicBool,
    outbox: Outbox,
}

impl FakeBackend {
    /// The `idle` scenario.
    pub fn new() -> FakeBackend {
        FakeBackend::with_states([SessionState::Idle; 3])
    }

    pub fn scenario(name: &str) -> Option<FakeBackend> {
        match name {
            "idle" => Some(FakeBackend::new()),
            "busy" => Some(FakeBackend::with_states([SessionState::Running, SessionState::Idle, SessionState::Idle])),
            _ => None,
        }
    }

    fn with_states(states: [SessionState; 3]) -> FakeBackend {
        let rows = SESSION_IDS
            .iter()
            .zip(TITLES)
            .zip(states)
            .filter_map(|((id, (title, project)), state)| {
                Some(SessionRow { id: SessionId::new(*id).ok()?, title: title.to_owned(), project: project.to_owned(), state })
            })
            .collect();
        FakeBackend { rows, sent: Mutex::new(Vec::new()), shut_down: AtomicBool::new(false), outbox: Outbox::default() }
    }

    /// Every command sent so far, oldest first.
    pub fn sent(&self) -> Vec<Command> {
        self.sent.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Whether `Backend::shutdown` ran.
    pub fn is_shut_down(&self) -> bool {
        self.shut_down.load(Ordering::SeqCst)
    }
}

impl Default for FakeBackend {
    fn default() -> FakeBackend {
        FakeBackend::new()
    }
}

impl Backend for FakeBackend {
    fn add_waker(&self, waker: Waker) {
        self.outbox.add_waker(waker);
    }

    fn send(&self, command: Command) {
        self.sent.lock().unwrap_or_else(PoisonError::into_inner).push(command.clone());
        match command {
            Command::LoadSessions => self.outbox.push([Event::Sessions(self.rows.clone())]),
        }
    }

    fn drain(&self) -> Vec<Event> {
        self.outbox.drain()
    }

    fn shutdown(&self) {
        eprintln!("{SHUTDOWN_MARK}");
        self.shut_down.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn sessions(backend: &FakeBackend) -> Vec<SessionRow> {
        backend.send(Command::LoadSessions);
        match backend.drain().as_slice() {
            [Event::Sessions(rows)] => rows.clone(),
            other => panic!("expected one Sessions event, got {other:?}"),
        }
    }

    #[test]
    fn every_scenario_lists_all_three_sessions() {
        for name in SCENARIOS {
            let Some(backend) = FakeBackend::scenario(name) else { panic!("{name} is listed but not built") };
            let ids: Vec<String> = sessions(&backend).iter().map(|r| r.id.to_string()).collect();
            assert_eq!(ids, SESSION_IDS, "{name}");
        }
        assert!(FakeBackend::scenario("nope").is_none());
    }

    #[test]
    fn busy_has_exactly_one_running_session_and_idle_none() {
        let busy = |name| sessions(&FakeBackend::scenario(name).unwrap_or_default()).iter().filter(|r| r.state.is_busy()).count();
        assert_eq!((busy("idle"), busy("busy")), (0, 1));
    }

    #[test]
    fn a_send_wakes_every_waker_and_drains_once() {
        let backend = FakeBackend::new();
        let woke = Arc::new(AtomicUsize::new(0));
        for _ in 0..2 {
            let woke = Arc::clone(&woke);
            backend.add_waker(Arc::new(move || {
                woke.fetch_add(1, Ordering::SeqCst);
            }));
        }
        backend.send(Command::LoadSessions);
        assert_eq!(woke.load(Ordering::SeqCst), 2);
        assert_eq!(backend.drain().len(), 1);
        assert!(backend.drain().is_empty());
        assert_eq!(backend.sent(), vec![Command::LoadSessions]);
    }
}
