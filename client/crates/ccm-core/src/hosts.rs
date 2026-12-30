//! The host manager: every session's CLI host, app-wide, over drivers from any `DriverFactory`, so the real backend's
//! CLIs and the tests' scripted drivers run through one implementation.
//!
//! It runs the domain machines and nothing else decides: the `HostRegistry` (one host per session, spawned lazily on
//! the first `Send`, never on open; generations, numbering, phases), a `Queue` per session (what to write and when, and
//! what goes back to the composer), a `RequestLock` per session (one answer in flight; Close refused while the user is
//! asked) and the focus `Router` (each host's home window, the close guard, links). A driver event goes: sink →
//! `HostRegistry::observe` (drops a replaced host's events, numbers them, authors phases) → the machines → driver
//! inputs → `Event::Chat`, plus `Event::Activity` whenever a session's run state or phase changes.
//!
//! One lock holds all of it. Driver calls under it never block (a driver's writer thread owns its stdin); ending a
//! driver can take `timing::CLOSE_GRACE`, so it happens after the lock is released.

mod author;
mod chat;
mod clis;
pub use clis::Clis;
mod delete;
pub use delete::DELETING;
pub(crate) use delete::Reservation;
mod headless;
mod launch;
mod probe;
mod remote;
mod runner;
mod session;
mod step;
mod stores;
mod windows;
mod workspace;
pub use workspace::WorkspaceReservation;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use ccm_domain::backend::chat::{ChatCommand, ChatEvent, ChatInfo, RunState};
use ccm_domain::machines::focus::{GuardScope, Router};
use ccm_domain::machines::host::HostRegistry;
use ccm_domain::session::{Provider, SessionId, SessionRow};
use ccm_domain::window::{CloseDecision, WindowKey};
use ccm_domain::{Command, Event};

use crate::driver::{ChatDriver, DriverError, DriverFactory, DriverSpec, NativeCall, NativeDone, TitleDone, UsageDone, UsageFailure};
use crate::timing;
use crate::util::{lock, wait};

pub use chat::{NO_PROVIDER, PROVIDER_FIXED};
pub use launch::{Cli, Launch};
use session::Session;
use step::Step;
pub use stores::{BranchOf, Clock, HostStores, InfoCache, MemoryInfos, MovedTo, PendingPrompts, ReturnedPrompts, wall_clock};

/// A fresh prompt id: a UUID, as Claude writes a prompt's id as its line's `uuid` in the session file.
pub fn new_prompt_id() -> ccm_domain::backend::chat::PromptId {
    ccm_domain::backend::chat::PromptId(uuid::Uuid::new_v4().to_string())
}

/// A fresh id for a workspace the app asks for (`ProjectAction::CreateWorkspace`).
pub fn new_creation_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// Where the backend's events go, in order; called under the hosts' lock, so it must never call back into `Hosts`.
pub type EventSink = Arc<dyn Fn(Vec<Event>) + Send + Sync>;

/// Every session's host, app-wide. Cheap to clone; every clone is the same manager.
#[derive(Clone)]
pub struct Hosts {
    inner: Arc<Inner>,
}

struct Inner {
    factory: Arc<dyn DriverFactory>,
    events: EventSink,
    stores: HostStores,
    state: Mutex<State>,
    released: Condvar,
    closes: Arc<Closes>,
}

/// How many drivers are being ended off the lock: the quit waits for those a Close started as well as its own.
#[derive(Default)]
struct Closes {
    running: Mutex<usize>,
    changed: Condvar,
}

/// A session `NewSession` minted, until its CLI takes a prompt or discovery lists it.
struct Minted {
    cwd: String,
    /// A host was started for it, so its provider is fixed.
    hosted: bool,
}

/// What the lock guards.
#[derive(Default)]
struct State {
    owners: BTreeMap<SessionId, BTreeMap<ccm_domain::backend::chat::PromptId, u64>>,
    registry: HostRegistry,
    deleting: BTreeSet<SessionId>,
    workspaces: Option<claude_code_manager_core::registry::RegistryStore>,
    reserved: BTreeSet<uuid::Uuid>,
    router: Router,
    sessions: BTreeMap<SessionId, Session>,
    /// Which session each driver generation belongs to: a rekey moves the session, never the generation.
    generations: BTreeMap<u64, SessionId>,
    /// Provider and working folder of every session discovery listed or `SetProvider` named: the only sessions a host
    /// may start for.
    catalog: BTreeMap<SessionId, (Provider, Option<String>)>,
    /// Sessions `NewSession` minted whose CLI has taken no prompt yet, so it has written no file any list shows.
    minted: BTreeMap<SessionId, Minted>,
    /// The id each rekeyed session had before its CLI named it, to the one it has now: a window's command under the
    /// old id, sent before it heard the rekey, reaches the session. Dropped when that session's host ends.
    forwards: BTreeMap<SessionId, SessionId>,
    /// The last `Event::Activity` sent, so an unchanged list is not sent again.
    activity: Vec<ccm_domain::backend::SessionActivity>,
    /// `shutdown` ran: windows closing now never close hosts again, and links go nowhere.
    quitting: bool,
    /// How the next host starts; a running one keeps what it started with.
    launch: Launch,
    /// What each provider's CLI last said of itself, for snapshots of sessions with no info of their own.
    infos: BTreeMap<Provider, ChatInfo>,
    /// The providers whose CLI is being asked what it offers, or could not say since the last Settings change.
    probes: BTreeMap<Provider, probe::Probing>,
    /// Providers whose models were read from disk at start, a previous run's list that may miss a model released since:
    /// shown until their CLI is asked again or a host reports, whose models then replace it.
    reprobe: BTreeSet<Provider>,
}

/// Live hosts with their OS window numbers plus OS window numbers for non-hosted sessions, read under one lock.
pub struct StatusSnapshot {
    pub hosted: Vec<(ccm_domain::backend::SessionActivity, Option<i64>)>,
    pub unhosted_windows: BTreeMap<SessionId, i64>,
}

impl Hosts {
    /// A manager starting drivers from `factory` as `launch` says, sending its events to `events` and keeping what
    /// outlives it in `stores`. Nothing is read until `load_infos`.
    pub fn new(factory: Arc<dyn DriverFactory>, launch: Launch, events: EventSink, stores: HostStores) -> Hosts {
        let state = Mutex::new(State { launch, ..State::default() });
        Hosts { inner: Arc::new(Inner { factory, events, stores, state, released: Condvar::new(), closes: Arc::default() }) }
    }

    /// Reads each provider's cached info, which snapshots of sessions with none of their own answer until a CLI says
    /// more; it blocks on disk, so never call it on a UI thread.
    pub fn load_infos(&self) {
        match self.inner.stores.infos.load() {
            Ok(infos) => {
                let mut state = self.inner.lock();
                state.reprobe = infos.values().filter(|i| !i.models.is_empty()).map(|i| i.provider).collect();
                state.infos = infos;
            }
            Err(err) => eprintln!("ccm-core: reading the cached chat info: {err}"),
        }
    }

    /// Changes how later hosts start (Settings changed); running hosts keep what they started with, and a CLI that
    /// could not say what it offers is asked again.
    pub fn configure(&self, edit: impl FnOnce(&mut Launch)) {
        let mut state = self.inner.lock();
        edit(&mut state.launch);
        state.probes.retain(|_, p| *p == probe::Probing::Asking);
    }

    /// Notes each listed session's provider and working folder, which a host needs to start.
    pub fn learn(&self, rows: &[SessionRow]) {
        let mut state = self.inner.lock();
        for row in rows {
            state.minted.remove(&row.id);
            state.catalog.insert(row.id.clone(), (row.provider, row.cwd.clone()));
        }
    }

    /// The provider `session` runs on: discovery's, or the one `SetProvider` named.
    pub fn provider(&self, session: &SessionId) -> Option<Provider> {
        self.inner.lock().catalog.get(session).map(|(provider, _)| *provider)
    }

    /// Handles a command that is the host manager's (`NewSession`, `Chat`, `ChooseProvider`, the window commands,
    /// `OpenUrl`) and hands any other back.
    pub fn handle(&self, command: Command) -> Option<Command> {
        self.handle_for(command, None)
    }

    pub(crate) fn handle_for(&self, command: Command, owner: Option<u64>) -> Option<Command> {
        match command {
            Command::NewSession { cwd, ask } => self.step(|s| s.new_session(cwd, ask)),
            Command::Chat { session, window, command } => {
                // A Close hands back what the CLI never took: what its file already holds is settled first.
                if matches!(command, ChatCommand::Close { .. } | ChatCommand::CloseIdle) {
                    self.before_disk_delta(&session);
                }
                let remote = self.step(|s| {
                    let session = s.current(&session);
                    s.chat(&session, &window, command, owner);
                    s.st.sessions.get(&s.current(&session)).and_then(Session::client)
                });
                if let Some(client) = remote {
                    client.flush();
                }
            }
            Command::WindowOpened { key, window_number } => self.step(|s| s.window_opened(&key, window_number)),
            Command::WindowListening { key } => self.step(|s| s.window_listening(&key)),
            Command::WindowClosed { key } => self.step(|s| s.window_closed(&key)),
            Command::WindowFocused { key } => self.step(|s| s.window_focused(&key)),
            Command::WindowShows { key, session } => self.step(|s| s.window_shows(&key, session)),
            Command::ClaimHosts { key, sessions } => self.step(|s| s.window_claim_hosts(&key, sessions)),
            Command::OpenUrl { url } => self.step(|s| s.open_url(&url)),
            Command::ChooseProvider { provider } => self.step(|s| s.choose_provider(provider)),
            other => return Some(other),
        }
        None
    }

    pub(crate) fn windows(&self) -> Vec<String> {
        self.inner.lock().router.windows().map(ToString::to_string).collect()
    }

    /// A closing generation stays registered until its driver reports Exit and releases the session lock.
    pub fn generation(&self, id: &SessionId) -> Option<(u64, ccm_domain::backend::chat::HostPhase)> {
        let state = self.inner.lock();
        let slot = state.registry.slot(state.forwards.get(id).unwrap_or(id))?;
        Some((slot.host, slot.phase))
    }

    /// Every session with a host, as `Event::Activity` last named them.
    pub fn activity(&self) -> Vec<ccm_domain::backend::SessionActivity> {
        self.inner.lock().activity.clone()
    }

    /// `activity`, each host with its home window's OS number (`session-status.json`'s `window`). Both are read under
    /// one lock, so a closing window's hosts move straight to the number of the window that took them.
    pub fn activity_numbered(&self) -> Vec<(ccm_domain::backend::SessionActivity, Option<i64>)> {
        let state = self.inner.lock();
        state.activity.iter().map(|a| (a.clone(), state.router.status_window(&a.session))).collect()
    }

    /// Live hosts with their OS window numbers plus OS window numbers for non-hosted sessions (ended hosts' remembered
    /// homes and sessions currently shown in a numbered window), read under one lock.
    pub fn status_snapshot(&self) -> StatusSnapshot {
        let state = self.inner.lock();
        let hosted = state.activity.iter().map(|a| (a.clone(), state.router.status_window(&a.session))).collect();
        let unhosted_windows = state.router.status_windows();
        StatusSnapshot { hosted, unhosted_windows }
    }

    /// Asks Claude for a fresh title from `description` with no session, in Claude's own folder as a probe runs, beside
    /// any host `session` has, which hears nothing of it; `done` hears the answer from any thread.
    pub fn regenerate_title(&self, session: &SessionId, description: String, done: TitleDone) {
        let spec = self.inner.lock().launch.one_shot_spec(Provider::Claude, session);
        match spec {
            Ok(spec) => self.inner.factory.regenerate_title(spec, description, done),
            Err(why) => done(Err(ccm_domain::backend::TitleFailure::Failed(why))),
        }
    }

    /// Fetches `provider`'s account limits with no session, in the provider's own folder as a probe runs; `done` hears
    /// the answer from any thread.
    pub fn usage(&self, provider: Provider, done: UsageDone) {
        let spec = SessionId::new("usage").map_err(|e| e.to_string()).and_then(|id| self.inner.lock().launch.one_shot_spec(provider, &id));
        match spec {
            // A provider's folder is missing until its CLI first runs; spawning into it would read as a missing CLI.
            Ok(spec) if !spec.cwd.is_dir() => self.inner.factory.usage(provider, DriverSpec { cwd: std::env::temp_dir(), ..spec }, done),
            Ok(spec) => self.inner.factory.usage(provider, spec, done),
            Err(why) => done(Err(UsageFailure::Failed(why))),
        }
    }

    /// Application quit accounts for busy hosts even when no window owns them.
    pub fn guard(&self, window: Option<&str>) -> CloseDecision {
        let state = self.inner.lock();
        match window.and_then(WindowKey::parse) {
            Some(key) => state.router.guard(GuardScope::Window(&key)),
            None => ccm_domain::close_decision(state.activity.iter().map(|a| (&a.session, a.state))),
        }
    }

    /// Whether Claude's titling is switched off in the environment `regenerate_title` would ask Claude in.
    pub fn titles_opted_out(&self, session: &SessionId) -> bool {
        let spec = self.inner.lock().launch.one_shot_spec(Provider::Claude, session);
        spec.is_ok_and(|spec| self.inner.factory.titles_opted_out(spec))
    }

    /// Whether `session`'s host is in a turn or Agy's detached work now, which its windows' live folds draw as it streams.
    pub fn streams(&self, session: &SessionId) -> bool {
        let state = self.inner.lock();
        state
            .sessions
            .get(session)
            .is_some_and(|s| (s.driver.is_some() || s.remote.is_some()) && (s.run != RunState::Idle || s.live.is_streaming()))
    }

    /// Runs `call` on `session`'s files through one short run of `provider`'s CLI, off the lock; it blocks until the CLI
    /// answers or `timing::ONE_SHOT` passes, so call it on a thread nothing else waits on.
    pub fn native(&self, provider: Provider, call: NativeCall) -> Result<NativeDone, String> {
        let session = match &call {
            NativeCall::Fork { session, .. } | NativeCall::Archive { session } => session.clone(),
        };
        let spec = self.inner.lock().launch.one_shot_spec(provider, &session)?;
        self.inner.factory.native(provider, spec, call).map_err(|err| match err {
            DriverError::Spawn(why) | DriverError::Unsupported(why) | DriverError::Refused(why) => why,
            DriverError::Gone | DriverError::NotRunning => err.to_string(),
        })
    }

    /// The process group of `session`'s CLI while it runs.
    pub fn pgid(&self, session: &SessionId) -> Option<i32> {
        let state = self.inner.lock();
        if let Some(driver) = state.sessions.get(session).and_then(|s| s.driver.as_ref()) {
            return driver.pgid();
        }
        let current = state.forwards.get(session).unwrap_or(session);
        state.sessions.get(current)?.remote.as_ref()?.client.pgid
    }

    /// A view's tail read `session`'s file and is about to send the delta: its driver, a closing one included, settles
    /// what the file now shows (`ChatDriver::sync_before_disk_delta`) first. The driver runs off the lock, since its
    /// sink takes it.
    pub fn before_disk_delta(&self, session: &SessionId) {
        let (driver, client) = {
            let state = self.inner.lock();
            let session = state.forwards.get(session).unwrap_or(session);
            let Some(s) = state.sessions.get(session) else { return };
            (s.driver.clone().or_else(|| s.closing.clone().map(|c| c.1)), s.client())
        };
        if let Some(client) = client {
            client.sync();
        }
        if let Some(driver) = driver {
            driver.sync_before_disk_delta();
        }
    }

    /// Quit: closes every host, keeps every unread prompt in `returned` synchronously (the next launch's
    /// `TakeReturned` gives it back), and waits up to `timing::EXIT_AFTER_FLUSH` for every CLI to end, those an earlier
    /// Close is still ending included. A second call finds nothing to do.
    pub fn shutdown(&self) {
        // Quitting hands back what each CLI never took: what its file already holds is settled first, off the lock.
        let (running, remotes) = {
            let st = self.inner.lock();
            (
                st.sessions.values().filter_map(|s| s.driver.clone()).collect::<Vec<_>>(),
                st.sessions.values().filter_map(Session::client).collect::<Vec<_>>(),
            )
        };
        for client in &remotes {
            client.sync();
        }
        for driver in running {
            driver.sync_before_disk_delta();
        }
        let drivers = self.step(|s| s.quit());
        let deadline = Instant::now() + timing::EXIT_AFTER_FLUSH;
        for driver in drivers {
            self.inner.closes.spawn(driver);
        }
        self.inner.closes.wait_all(deadline);
        for client in remotes {
            client.wait_end();
        }
    }

    /// Runs `f` under the lock, sends what it queued, then, off the lock, ends the drivers it let go of and asks the
    /// CLIs it wants to hear from.
    fn step<R>(&self, f: impl FnOnce(&mut Step<'_>) -> R) -> R {
        let (result, after) = {
            let mut state = self.inner.lock();
            let mut step = Step::new(&self.inner, &mut state);
            let result = f(&mut step);
            let (events, after) = step.finish();
            if !events.is_empty() {
                (self.inner.events)(events);
            }
            (result, after)
        };
        for driver in after.closing {
            self.inner.closes.spawn(driver);
        }
        for (provider, spec) in after.probing {
            self.probe(provider, spec);
        }
        result
    }
}

impl Inner {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// A driver of generation `host` reported `event`.
    fn on_driver(self: &Arc<Inner>, host: u64, event: ChatEvent) {
        Hosts { inner: Arc::clone(self) }.step(|s| s.driver_event(host, event));
    }
}

impl Closes {
    /// Ends `driver` on a thread of its own: it can take `timing::CLOSE_GRACE`.
    fn spawn(self: &Arc<Closes>, driver: Arc<dyn ChatDriver>) {
        *self.lock() += 1;
        let closes = Arc::clone(self);
        let close = move || {
            driver.close();
            drop(driver);
            closes.ended();
        };
        if let Err(err) = std::thread::Builder::new().name("ccm-host-close".into()).spawn(close) {
            self.ended();
            eprintln!("ccm-core: could not start a thread to end a CLI ({err}); its process group ends when the app does");
        }
    }

    fn ended(&self) {
        let mut running = self.lock();
        *running = running.saturating_sub(1);
        self.changed.notify_all();
    }

    /// Waits until no driver is being ended, or `deadline` passes.
    fn wait_all(&self, deadline: Instant) {
        let mut running = self.lock();
        while *running > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            running = wait(&self.changed, running, left);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, usize> {
        lock(&self.running)
    }
}
