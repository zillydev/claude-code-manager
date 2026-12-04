//! `FakeBackend`: the backend for views, L3 tests and `--fake-scenario` runs, deterministic and in memory. It runs the
//! very `hosts::Hosts` the real backend runs (the domain machines: lazy spawn, queue/steer/return, the request lock,
//! close refusal, router and link routing, the close guard) over `FakeDriverFactory`'s scripted drivers, beside an
//! in-memory store whose files are the drivers' `Disk`. Its pieces:
//!
//! - `script`, `driver`, `hooks`: `FakeDriverFactory` / `FakeDriver`, scripted in-memory hosts behind the real driver
//!   contract, with points a test can hold and release, and injected events and exits.
//! - `disk`: the in-memory session files those drivers write, and a tail that turns their growth into deltas.
//! - `data`: the named scenarios (`scenario_data`): rows, transcripts, meta, settings, scripts and mid-turn starts.
//! - `store`: rows, transcripts, meta, settings, lineage, find, fork and delete over the disk; `serve` answers commands.
//! - `inject`: `BackendHooks`, a test's handle on the drivers and the store.

pub mod data;
pub mod disk;
mod driver;
pub mod hooks;
mod inject;
pub mod script;
mod serve;
mod store;

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

pub use data::{DATA_SCENARIOS, LiveStart, SESSION_IDS, ScenarioData, scenario_data};
pub use disk::{Disk, DiskTail};
pub use driver::{FakeDriver, FakeDriverFactory};
pub use hooks::FakeHooks;
pub use inject::BackendHooks;
pub use script::{Beat, DriverScript, Reply, Start};
pub use store::FAKE_AGY;

use crate::hosts::Hosts;
use crate::persist::{Opener, RecordingOpener};
use crate::util::lock;
use crate::{Backend, Command, Event, Waker};
use serve::Shared;

/// Every scenario `FakeBackend::scenario` builds: the shell's `idle` (three idle sessions) and `busy` (the same with
/// the first one's turn running, so a window hosting it refuses to close), then every one of `DATA_SCENARIOS`.
pub const SCENARIOS: [&str; 17] = [
    "idle",
    "busy",
    "inbox",
    "empty",
    "long-session",
    "claude-streaming",
    "agy-streaming",
    "claude-question",
    "agy-interaction-question",
    "agy-elicitation-form",
    "permission-warning",
    "queued-three",
    "error-states",
    "torture-formatting",
    "lineage-family",
    "rewound-branch",
    "cards",
];

/// The window a scenario's mid-turn sessions were started from, so it owns their hosts: the key the app's first
/// window gets (`WindowKeys` numbers from 1).
pub const SCENARIO_WINDOW: &str = "main#1";

/// What `Backend::shutdown` prints on stderr, so a binary run shows its quit hook reached the backend.
pub const SHUTDOWN_MARK: &str = "ccm-core: fake backend shut down";

/// How far past a scenario's newest turn the fake's clock reads, so its rows say "1h", "2d" and so on.
pub const FAKE_NOW_AFTER_MS: i64 = 3_600_000;

pub struct FakeBackend {
    hosts: Hosts,
    factory: FakeDriverFactory,
    shared: Arc<Shared>,
    zed: RecordingOpener,
    /// Set by `fail_zed`: every later `OpenInZed` fails with it.
    zed_error: Mutex<Option<String>>,
    /// Set by `fail_previews`: every later `MessagePreviews` fails with it.
    previews_error: Mutex<Option<String>>,
    /// The clock: an hour past the scenario's newest turn, until a test moves it on.
    now_ms: AtomicI64,
    sent: Mutex<Vec<Command>>,
    shut_down: AtomicBool,
}

impl FakeBackend {
    /// The `idle` scenario.
    pub fn new() -> FakeBackend {
        FakeBackend::from_data(data::idle())
    }

    /// The scenario `name`, one of `SCENARIOS`, its mid-turn sessions already where it shows them.
    pub fn scenario(name: &str) -> Option<FakeBackend> {
        scenario_data(name).map(FakeBackend::from_data)
    }

    /// A backend over `data`: its rows listed, its files on the disk, its scripts playing, and each of its `live`
    /// sessions started from `SCENARIO_WINDOW` and parked where the scenario says before this returns.
    pub fn from_data(data: ScenarioData) -> FakeBackend {
        let factory = FakeDriverFactory::from_scenario(&data);
        let (shared, hosts) = serve::wire(&data, &factory);
        let newest = data.rows.iter().filter_map(|r| r.last_event_ms.or(Some(r.mtime_ms))).max().unwrap_or(data::BASE_MS);
        let backend = FakeBackend {
            hosts,
            factory,
            shared,
            zed: RecordingOpener::new(),
            zed_error: Mutex::new(None),
            previews_error: Mutex::new(None),
            now_ms: AtomicI64::new(newest + FAKE_NOW_AFTER_MS),
            sent: Mutex::new(Vec::new()),
            shut_down: AtomicBool::new(false),
        };
        backend.start_live(&data.live);
        backend
    }

    /// Every command sent so far, oldest first.
    pub fn sent(&self) -> Vec<Command> {
        lock(&self.sent).clone()
    }

    /// Moves the clock on by `ms`, as time passing would.
    pub fn advance_clock(&self, ms: i64) {
        self.now_ms.fetch_add(ms, Ordering::SeqCst);
    }

    /// Whether `Backend::shutdown` ran.
    pub fn is_shut_down(&self) -> bool {
        self.shut_down.load(Ordering::SeqCst)
    }

    /// A test's handle on the scripted drivers (hold, release, inject, wait) and on the store's files and list.
    pub fn hooks(&self) -> BackendHooks {
        BackendHooks::new(self.factory.hooks(), Arc::clone(&self.shared), self.hosts.clone())
    }

    /// Every folder `Command::OpenInZed` opened, oldest first (the fake opens nothing).
    pub fn zed_opens(&self) -> Vec<String> {
        self.zed.effects().into_iter().map(|(_, dir)| dir).collect()
    }

    /// Makes every later `OpenInZed` answer `Event::Failed` with `error`, as a Mac without Zed would; `None` opens again.
    pub fn fail_zed(&self, error: Option<String>) {
        *lock(&self.zed_error) = error;
    }

    /// Makes every later `MessagePreviews` answer `Event::Failed`, as an unreadable file would; `None` reads again.
    pub fn fail_previews(&self, error: Option<String>) {
        *lock(&self.previews_error) = error;
    }

    /// Why a previews ask fails now, if `fail_previews` said so.
    fn previews_error(&self) -> Option<String> {
        lock(&self.previews_error).clone()
    }

    fn open_zed(&self, dir: &str) -> Result<(), String> {
        match lock(&self.zed_error).clone() {
            Some(error) => Err(error),
            None => self.zed.open_zed(std::path::Path::new(dir)),
        }
    }

    /// Starts each of `live`'s sessions as a window would, and waits until it parks where the scenario says.
    fn start_live(&self, live: &[LiveStart]) {
        if live.is_empty() {
            return;
        }
        self.serve(Command::WindowOpened { key: SCENARIO_WINDOW.to_owned(), window_number: None });
        let hooks = self.factory.hooks();
        for start in live {
            for point in &start.hold {
                hooks.hold(&start.session, point);
            }
            // Each prompt goes out once the last one parked, so the first starts the turn and the rest queue or steer.
            for (prompt, text) in &start.prompts {
                let send = ccm_domain::backend::ChatCommand::Send { prompt: prompt.clone(), text: text.clone(), images: Vec::new() };
                self.serve(Command::Chat { session: start.session.clone(), window: SCENARIO_WINDOW.to_owned(), command: send });
                self.settle(&start.session);
            }
        }
    }

    /// Waits until `session`'s driver has taken every input and parked (or ended); a CLI that never started has none.
    fn settle(&self, session: &ccm_domain::SessionId) {
        let hooks = self.factory.hooks();
        if !hooks.started(session) {
            return;
        }
        if hooks.wait_settled(session, crate::timing::FAKE_SCENARIO_START).is_none() {
            eprintln!("ccm-core: fake session {session} never parked where its scenario starts it");
        }
    }
}

impl Default for FakeBackend {
    fn default() -> FakeBackend {
        FakeBackend::new()
    }
}

impl Backend for FakeBackend {
    fn add_waker(&self, waker: Waker) {
        self.shared.add_waker(waker);
    }

    fn send(&self, command: Command) {
        lock(&self.sent).push(command.clone());
        self.serve(command);
    }

    fn guard(&self, window: Option<&str>) -> ccm_domain::CloseDecision {
        self.hosts.guard(window)
    }

    fn drain(&self) -> Vec<Event> {
        self.shared.drain()
    }

    fn now_ms(&self) -> i64 {
        self.now_ms.load(Ordering::SeqCst)
    }

    fn utc_offset_min(&self, _at_ms: i64) -> i32 {
        0
    }

    fn paths(&self) -> Option<crate::DataPaths> {
        None
    }

    /// The quit: every host closes and hands back what it never read (the hosts' quit runs once however often this is
    /// called), and the mark is printed on every call, so a binary run shows how often its quit hook ran.
    fn shutdown(&self) {
        self.shut_down.store(true, Ordering::SeqCst);
        self.hosts.shutdown();
        eprintln!("{SHUTDOWN_MARK}");
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use ccm_domain::SessionRow;

    use super::*;

    fn sessions(backend: &FakeBackend) -> Vec<SessionRow> {
        backend.drain();
        backend.send(Command::LoadSessions);
        let events = backend.drain();
        let Some(Event::Sessions(rows)) = events.first() else { panic!("expected Sessions first, got {events:?}") };
        rows.clone()
    }

    #[test]
    fn scenarios_are_the_shell_then_every_data_scenario_and_each_builds() {
        assert_eq!(SCENARIOS[..2], ["idle", "busy"]);
        assert_eq!(SCENARIOS[2..], DATA_SCENARIOS);
        for name in ["idle", "busy"] {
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
        let answer = backend.drain();
        assert!(matches!(&answer[..], [Event::Sessions(_), Event::Tools { .. }]), "the list and its tools: {answer:?}");
        assert!(backend.drain().is_empty());
        assert_eq!(backend.sent(), vec![Command::LoadSessions]);
    }

    #[test]
    fn the_clock_reads_an_hour_past_the_newest_turn_and_zed_fails_once_told() {
        let backend = FakeBackend::new();
        let newest = sessions(&backend).iter().filter_map(|r| r.last_event_ms).max().unwrap_or_default();
        assert_eq!(backend.now_ms(), newest + FAKE_NOW_AFTER_MS);
        backend.advance_clock(1_000);
        assert_eq!(backend.now_ms(), newest + FAKE_NOW_AFTER_MS + 1_000, "a test moves it on");
        backend.send(Command::OpenInZed { dir: "/fake/code/web-app".into() });
        backend.fail_zed(Some("Zed isn't installed".into()));
        backend.send(Command::OpenInZed { dir: "/fake/code/core".into() });
        assert_eq!(backend.zed_opens(), ["/fake/code/web-app"]);
        let failed = backend.drain().into_iter().find(|e| matches!(e, Event::Failed { .. }));
        assert_eq!(failed, Some(Event::Failed { what: "open in zed".into(), error: "Zed isn't installed".into() }));
    }

    #[test]
    fn previews_fail_once_told_and_read_again_after() {
        let backend = FakeBackend::new();
        let session = sessions(&backend)[0].id.clone();
        backend.fail_previews(Some("unreadable".into()));
        backend.send(Command::MessagePreviews { session: session.clone(), messages: vec!["m".into()] });
        let failed = backend.drain().into_iter().find(|e| matches!(e, Event::Failed { .. }));
        assert_eq!(failed, Some(Event::Failed { what: "message previews".into(), error: "unreadable".into() }));
        backend.fail_previews(None);
        backend.send(Command::MessagePreviews { session, messages: vec!["m".into()] });
        assert!(backend.drain().iter().any(|e| matches!(e, Event::MessagePreviews { .. })));
    }
}
