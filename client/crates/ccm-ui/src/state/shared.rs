//! The first window to drain the backend folds shared data and queues private answers for their owners.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ccm_core::{Backend, Command, Event, Waker};
use ccm_domain::backend::{Config, MetaCommand, ProjectAction, ProjectsCommand};
use ccm_domain::{MachineId, Provider, SessionId, SessionKey, WindowKey, WindowKeys};
use rune::WindowHandle;

pub(in crate::state) use self::chat::Ran;
pub use self::first_send::{FirstSend, LazyStep, Pressed};
pub use self::route::WindowEvent;
use super::capture::Draw;
use super::catalog::{Again, Data, META_FAILURE, SETTINGS_FAILURE, Versions, ZedAnswer};
use super::update::Updates;
use crate::update::{RelaunchWindow, UpdateHost, valid_placement};
use crate::windows::WindowSpawn;
use ccm_domain::window::WindowKind;

pub struct Shared {
    backend: Arc<dyn Backend>,
    keys: Mutex<WindowKeys>,
    catalog: Mutex<Data>,
    registry: Mutex<Registry>,
    /// The first window's setup asked for the list, the settings and the meta.
    loaded: AtomicBool,
    /// The user's home folder, which `~` in a typed or configured folder means.
    home: Option<String>,
    /// How Copy as image draws a turn: the views' offscreen render.
    draw: Draw,
    /// A test holds the backend's events in its queue, to fold them after input that would otherwise come later.
    held_for_test: AtomicBool,
    updates: Updates,
    /// The app's quit began (`stop_first_sends`).
    quitting: AtomicBool,
}

/// How long a restored sibling suppresses queued launch focus after Space placement finishes if no blur or
/// restarting-window focus arrives first.
const RELAUNCH_FOCUS_SETTLE_MS: i64 = 500;

/// Suppresses synthetic OS focus on a restored sibling window while macOS opens it on the active Space before moving
/// it to its saved Space and returning focus to the restarting window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum RestoringFocus {
    #[default]
    Ready,
    Placing,
    Settling {
        until_ms: i64,
    },
}

/// One open window's slot.
#[derive(Default)]
struct Slot {
    inbox: Vec<WindowEvent>,
    waker: Option<Waker>,
    /// Set once the native window exists: `on_ready` for the first window, `open_window` for the others.
    handle: Option<WindowHandle>,
    /// The session the window opened for (a link's). The app never reads it back, as the window's `State` starts with
    /// it; a headless test, where Rune builds no runtime for the window, reads it to see what the window opened to.
    opened_for: Option<SessionId>,
    /// A native number a test gives a window that has no native handle.
    number_for_test: Option<u32>,
    /// The session the window shows, whose box takes the texts handed back to it.
    showing: Option<SessionId>,
    /// The start screen the window shows of a workspace not made yet, by its draft's key.
    starting: Option<String>,
    kind: WindowKind,
    focus_seq: u64,
    mounted: bool,
    undo: Vec<ccm_domain::backend::todos::UndoReceipt>,
    /// It holds text a quit would lose.
    drafts: bool,
    relaunch_state: serde_json::Value,
    placement: Option<(Arc<AtomicUsize>, WindowKey)>,
    restoring_focus: RestoringFocus,
    flushed: bool,
}

#[derive(Default)]
struct Registry {
    windows: BTreeMap<WindowKey, Slot>,
    /// Which window opened each transcript view.
    views: BTreeMap<u64, WindowKey>,
    /// The machine each open transcript view reads from.
    view_machines: BTreeMap<u64, MachineId>,
    /// The last number handed out: transcript views and fork asks each take the next, so none is ever reused.
    numbers: u64,
    /// Global finds in flight, oldest first: the window that asked, the query and the page.
    finds: Vec<(WindowKey, String, u32)>,
    focus_seq: u64,
    quit_owner: Option<WindowKey>,
    todos: BTreeMap<u64, todos::Pending>,
    /// The window last asked to come forward, whether or not it has a native handle to do it with.
    focus_asked: Option<WindowKey>,
    /// A count of changes to which windows are open, which every Open tab counts and labels its hosts by.
    version: u64,
    shutdown: bool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    /// The registry subscribes to the backend once and wakes the windows open at each push, so a closed window's
    /// waker leaves with its slot rather than staying in the backend for the app's lifetime.
    pub fn new(backend: Arc<dyn Backend>, draw: Draw) -> Arc<Shared> {
        Shared::watching(backend, draw, Arc::new(crate::update::NoopUpdateHost))
    }

    /// `new`, with `update` watching the installed app for a newer build.
    pub fn watching(backend: Arc<dyn Backend>, draw: Draw, update: Arc<dyn UpdateHost>) -> Arc<Shared> {
        Arc::new_cyclic(|me: &std::sync::Weak<Shared>| {
            let me = me.clone();
            backend.add_waker(Arc::new(move || {
                if let Some(shared) = me.upgrade() {
                    shared.wake_all(None);
                }
            }));
            Shared::with(backend, draw, update)
        })
    }

    fn with(backend: Arc<dyn Backend>, draw: Draw, update: Arc<dyn UpdateHost>) -> Shared {
        let home = std::env::home_dir().map(|h| h.display().to_string());
        let mut catalog = Data::default();
        catalog.local_home.clone_from(&home);
        Shared {
            backend,
            keys: Mutex::new(WindowKeys::new()),
            catalog: Mutex::new(catalog),
            registry: Mutex::new(Registry::default()),
            loaded: AtomicBool::new(false),
            home,
            draw,
            held_for_test: AtomicBool::new(false),
            updates: Updates::new(update),
            quitting: AtomicBool::new(false),
        }
    }

    pub(crate) fn updates(&self) -> &Updates {
        &self.updates
    }

    /// `by` moved the update every window shows: the others redraw.
    pub(crate) fn update_moved(&self, by: &WindowKey) {
        self.wake_all(Some(by));
    }

    pub(crate) fn draw(&self) -> Draw {
        self.draw
    }

    pub(crate) fn last_flush(&self, key: &WindowKey) -> bool {
        let mut registry = lock(&self.registry);
        if let Some(slot) = registry.windows.get_mut(key) {
            slot.flushed = true;
        }
        // Only mounted windows receive Rune's quit hook. The final close can already have removed its slot.
        if registry.shutdown || registry.windows.values().any(|slot| slot.waker.is_some() && !slot.flushed) {
            return false;
        }
        registry.shutdown = true;
        true
    }

    /// Sends `command` to the machine its session lives on; a command naming no session goes as the backend routes it.
    pub fn send(&self, command: Command) {
        match command {
            Command::Delete { sessions } => {
                let mut by: BTreeMap<MachineId, Vec<SessionId>> = BTreeMap::new();
                {
                    let catalog = lock(&self.catalog);
                    for session in sessions {
                        by.entry(catalog.machine_of(&session)).or_default().push(session);
                    }
                }
                for (machine, sessions) in by {
                    self.backend.send_to(&machine, Command::Delete { sessions });
                }
            }
            command => match self.machine_for(&command) {
                Some(machine) => self.backend.send_to(&machine, command),
                None => self.backend.send(command),
            },
        }
    }

    /// Sends `command` to `machine`'s daemon.
    pub(crate) fn send_on(&self, machine: &MachineId, command: Command) {
        self.backend.send_to(machine, command);
    }

    /// The machine a session's command goes to; `None` for one the backend routes itself.
    fn machine_for(&self, command: &Command) -> Option<MachineId> {
        let session = match command {
            Command::Chat { session, .. }
            | Command::OpenTranscript { session, .. }
            | Command::MessagePreviews { session, .. }
            | Command::Fork { session, .. }
            | Command::RegenerateTitle { session, .. }
            | Command::Lineage { session } => session,
            Command::WindowShows { session: Some(session), .. } | Command::WindowReading { session, .. } => session,
            Command::CloseTranscript { view } => return lock(&self.registry).view_machines.get(view).cloned(),
            _ => return None,
        };
        Some(lock(&self.catalog).machine_of(session))
    }

    /// Sends the document writes the catalog made or released.
    fn send_writes(&self) {
        let writes = lock(&self.catalog).take_writes();
        for (machine, command) in writes {
            self.backend.send_to(&machine, command);
        }
    }

    pub(crate) fn backend(&self) -> &dyn Backend {
        self.backend.as_ref()
    }

    pub fn home(&self) -> Option<&str> {
        self.home.as_deref()
    }

    /// Takes `home` for This Mac's home, so a test's folders read as a user's own do.
    #[doc(hidden)]
    pub fn set_home_for_test(&self, home: &str) {
        let mut catalog = lock(&self.catalog);
        catalog.local_home = Some(home.to_owned());
        catalog.versions.machines += 1;
        drop(catalog);
        self.wake_all(None);
    }

    /// The backend's clock, epoch milliseconds.
    pub fn now_ms(&self) -> i64 {
        self.backend.now_ms()
    }

    /// `by` showed `session` up to its turn at `at_ms`: it reads as read in every window, the others woken to redraw.
    pub(super) fn viewed(&self, by: &WindowKey, session: &SessionId, at_ms: i64) {
        if lock(&self.catalog).view(session, at_ms) {
            self.wake_all(Some(by));
        }
    }

    /// `by` showed the card `call` waits on in `session`: no window counts it, the others woken to redraw.
    pub(super) fn saw_call(&self, by: &WindowKey, session: &SessionId, call: &str) {
        if lock(&self.catalog).see_call(session, call) {
            self.wake_all(Some(by));
        }
    }

    /// Wakes every window's view but `but`'s.
    fn wake_all(&self, but: Option<&WindowKey>) {
        let wakers: Vec<Waker> =
            lock(&self.registry).windows.iter().filter(|(k, _)| Some(*k) != but).filter_map(|(_, slot)| slot.waker.clone()).collect();
        wakers.iter().for_each(|wake| wake());
    }

    /// Sends a meta load or write: every window shows the write at once, so a second edit before the answer builds on
    /// the first rather than on the stored document.
    pub(super) fn edit_meta(&self, command: MetaCommand) {
        lock(&self.catalog).sending_meta(command);
        self.send_writes();
        self.wake_all(None);
    }

    /// Fetches `provider`'s limits (every provider's for `None`); every window shows it refreshing at once.
    pub(crate) fn refresh_usage(&self, provider: Option<Provider>) {
        let asked = lock(&self.catalog).metered();
        if asked.is_empty() {
            return;
        }
        self.asking_usage(asked.into_iter().filter(|p| provider.is_none_or(|only| only == *p)));
        self.send(Command::RefreshUsage { provider });
        self.wake_all(None);
    }

    /// The launch's first fetch, from `on_ready`. A `--realtime` headless capture runs `on_ready` too, and must never start
    /// the user's CLIs.
    pub fn start_usage(&self, headless: bool) {
        if !headless {
            self.refresh_usage(None);
        }
    }

    /// A hover's refresh: every provider never heard from or last fetched over `usage::STALE_MS` ago, each once.
    pub(super) fn refresh_stale_usage(&self) {
        let stale: Vec<Provider> = {
            let catalog = lock(&self.catalog);
            let metered = catalog.metered();
            catalog.usage.stale(self.now_ms()).into_iter().filter(|p| metered.contains(p)).collect()
        };
        self.asking_usage(stale.iter().copied());
        for provider in &stale {
            self.send(Command::RefreshUsage { provider: Some(*provider) });
        }
        if !stale.is_empty() {
            self.wake_all(None);
        }
    }

    fn asking_usage(&self, providers: impl Iterator<Item = Provider>) {
        let mut catalog = lock(&self.catalog);
        let usage = Arc::make_mut(&mut catalog.usage);
        providers.for_each(|p| usage.asking(p));
        catalog.versions.usage += 1;
    }

    /// Asks for a fresh title for `session` under an ask of its own, which every window shows as out at once.
    pub(super) fn regenerate_title(&self, session: SessionId) {
        let ask = self.next_number();
        lock(&self.catalog).asking_title(&session, ask);
        self.send(Command::RegenerateTitle { session, ask, automatic: false });
        self.wake_all(None);
    }

    /// Deletes `sessions`: a title out for any of them ends at once, so an answer folded before `Event::Deleted` never
    /// writes an alias behind the delete.
    pub(super) fn delete(&self, sessions: Vec<SessionId>) {
        lock(&self.catalog).forget_titles(&sessions);
        self.send(Command::Delete { sessions });
        self.wake_all(None);
    }

    /// `session`'s failed title is read (its menu opened): the failure line goes.
    pub(super) fn title_failure_read(&self, session: &SessionId) {
        if lock(&self.catalog).end_title(session, true) {
            self.wake_all(None);
        }
    }

    /// Takes Open in Zed's last failure away in every window, for an open about to go; that open's ticket.
    pub(super) fn opening_zed(&self) -> u64 {
        let ticket = lock(&self.catalog).opening_zed();
        self.wake_all(None);
        ticket
    }

    /// `run` of `automation` can be asked for again.
    pub(super) fn forget_run_failure(&self, automation: &str, run: &str) {
        lock(&self.catalog).forget_run_failure(automation, run);
        self.wake_all(None);
    }

    /// Takes Open in Zed's last failure away in every window.
    pub(super) fn dismiss_zed_failure(&self) {
        let dismissed = lock(&self.catalog).take_zed_failure().is_some();
        if dismissed {
            self.wake_all(None);
        }
    }

    /// Takes the last refused archive's word away in every window.
    pub(super) fn dismiss_archive_failure(&self) {
        let dismissed = lock(&self.catalog).take_archive_failure().is_some();
        if dismissed {
            self.wake_all(None);
        }
    }

    /// What became of the open `ticket` names; a failure is taken away in every window.
    pub(super) fn answer_zed(&self, ticket: u64) -> ZedAnswer {
        let answer = lock(&self.catalog).answer_zed(ticket);
        if matches!(answer, ZedAnswer::Failed(_)) {
            self.wake_all(None);
        }
        answer
    }

    /// Every open window's key, oldest first.
    pub fn open_keys(&self) -> Vec<WindowKey> {
        lock(&self.keys).open_keys().cloned().collect()
    }

    /// The first call asks the backend for the session list, the settings and the meta; later windows read the catalog.
    pub(crate) fn load_once(&self) {
        if !self.loaded.swap(true, Ordering::SeqCst) && !self.backend.initial_documents_queued() {
            self.send(Command::LoadTodos);
            self.send(Command::LoadSessions);
            self.send(Command::LoadSettings);
            self.edit_meta(MetaCommand::Load);
            self.compose(ccm_domain::backend::ComposerCommand::Load);
        }
    }

    /// A new window's key, with a slot from now on, opening to show `session`.
    #[cfg(test)]
    pub(crate) fn open_window(&self, label: &str, session: Option<SessionId>) -> WindowKey {
        self.register(label, &WindowSpawn::showing(session))
    }

    pub(crate) fn register(&self, label: &str, spawn: &WindowSpawn) -> WindowKey {
        let kind = spawn.kind();
        let key = lock(&self.keys).open(label);
        let mut registry = lock(&self.registry);
        registry
            .windows
            .insert(key.clone(), Slot { kind, relaunch_state: spawn.encode(), opened_for: spawn.opened_for(), ..Slot::default() });
        if kind.capabilities().hosts_sessions {
            registry.version += 1;
        }
        drop(registry);
        self.wake_all(Some(&key));
        key
    }

    /// The count of changes to the open windows.
    pub(super) fn windows_version(&self) -> u64 {
        lock(&self.registry).version
    }

    /// The session `key`'s window opened for.
    pub fn opened_for(&self, key: &WindowKey) -> Option<SessionId> {
        lock(&self.registry).windows.get(key)?.opened_for.clone()
    }

    pub(crate) fn set_relaunch_state(&self, key: &WindowKey, state: serde_json::Value) {
        if let Some(slot) = lock(&self.registry).windows.get_mut(key) {
            slot.relaunch_state = state;
        }
    }

    pub(crate) fn relaunch_state(&self, key: &WindowKey) -> Option<serde_json::Value> {
        Some(lock(&self.registry).windows.get(key)?.relaunch_state.clone())
    }

    /// Wakes `key`'s window alone.
    pub(crate) fn wake_window(&self, key: &WindowKey) {
        let waker = lock(&self.registry).windows.get(key).and_then(|slot| slot.waker.clone());
        if let Some(wake) = waker {
            wake();
        }
    }

    /// Marks a restored sibling window as placing so synthetic focus from macOS window creation never marks its
    /// session read before Space placement completes and returns focus to the restarting window.
    #[doc(hidden)]
    pub fn begin_restoring_focus(&self, key: &WindowKey) {
        if let Some(slot) = lock(&self.registry).windows.get_mut(key) {
            slot.restoring_focus = RestoringFocus::Placing;
        }
    }

    /// Transitions placing siblings to `Settling` and returns focus to the restarting window.
    pub fn finish_relaunch_placement(&self, focus_key: &WindowKey) {
        let until_ms = self.now_ms() + RELAUNCH_FOCUS_SETTLE_MS;
        {
            let mut registry = lock(&self.registry);
            for slot in registry.windows.values_mut() {
                if slot.restoring_focus == RestoringFocus::Placing {
                    slot.restoring_focus = RestoringFocus::Settling { until_ms };
                }
            }
        }
        self.focus(focus_key);
    }

    /// Returns `false` when `focused` is synthetic OS focus on a restored sibling window during update restart.
    pub(crate) fn accept_focus(&self, key: &WindowKey, focused: bool) -> bool {
        let now = self.now_ms();
        let mut registry = lock(&self.registry);
        let Some(slot) = registry.windows.get_mut(key) else { return false };
        match slot.restoring_focus {
            RestoringFocus::Ready => {
                if focused {
                    for other in registry.windows.values_mut() {
                        if matches!(other.restoring_focus, RestoringFocus::Settling { .. }) {
                            other.restoring_focus = RestoringFocus::Ready;
                        }
                    }
                }
                true
            }
            RestoringFocus::Placing => false,
            RestoringFocus::Settling { until_ms } => {
                if !focused {
                    slot.restoring_focus = RestoringFocus::Ready;
                    false
                } else if now >= until_ms {
                    slot.restoring_focus = RestoringFocus::Ready;
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Moves a restored window to its saved macOS Space before storing its handle (and publishing its window number),
    /// returning focus to the restarting window once every sibling finishes moving.
    pub(crate) fn finish_window_ready(self: &Arc<Self>, key: WindowKey, handle: WindowHandle, target_space: Option<u64>) {
        let wid = handle.window_number();
        let registry = Arc::clone(self);
        let finish = move || {
            registry.set_handle(&key, handle);
            registry.wake_window(&key);
            let placement = lock(&registry.registry).windows.get_mut(&key).and_then(|s| s.placement.take());
            registry.placed(placement);
        };
        if let (Some(wid), Some(space)) = (wid, target_space) {
            self.updates.host().move_window_to_space(wid, space, Box::new(finish));
        } else {
            finish();
        }
    }

    /// Snapshots every open window for an update restart, putting `active` first so Frame 1 reopens where the user was.
    pub fn relaunch_windows(&self, active: &WindowKey) -> Vec<RelaunchWindow> {
        let mut keys = self.open_keys();
        if let Some(pos) = keys.iter().position(|k| k == active) {
            let key = keys.remove(pos);
            keys.insert(0, key);
        }
        let registry = lock(&self.registry);
        let catalog = lock(&self.catalog);
        keys.into_iter()
            .filter_map(|key| {
                let slot = registry.windows.get(&key)?;
                let placement = slot.handle.as_ref().and_then(WindowHandle::placement).filter(valid_placement);
                let wid = slot.handle.as_ref().and_then(WindowHandle::window_number).or(slot.number_for_test);
                let space = wid.and_then(|wid| self.updates.host().window_space(wid));
                let mut envelope = RelaunchWindow { kind: slot.kind, placement, space, state: slot.relaunch_state.clone() };
                if !slot.kind.capabilities().hosts_sessions {
                    return Some(envelope);
                }
                let key_str = key.to_string();
                let session = slot
                    .showing
                    .clone()
                    .or_else(|| slot.waker.is_none().then(|| slot.opened_for.clone()).flatten())
                    .map(|id| SessionKey { machine: catalog.machine_of(&id), id });
                let mut claimed = std::collections::BTreeSet::new();
                for a in catalog.activity.iter().filter(|a| super::hosts::is_live(a) && a.window.as_deref() == Some(key_str.as_str())) {
                    claimed.insert(a.session.clone());
                }
                for row in catalog.rows.iter() {
                    if catalog.unread(row) && catalog.last_home.get(&row.id).map(String::as_str) == Some(key_str.as_str()) {
                        claimed.insert(row.id.clone());
                    }
                }
                let hosted = claimed.into_iter().map(|id| SessionKey { machine: catalog.machine_of(&id), id }).collect();
                let mut seed = WindowSpawn::decode(slot.kind, &slot.relaunch_state)?;
                seed.with_hosts(session, hosted);
                envelope.state = seed.encode();
                Some(envelope)
            })
            .collect()
    }

    /// Seeds `catalog.last_home` for sessions restored onto `key`, so subsequent restarts preserve cold unread homes.
    pub(super) fn remember_homes(&self, key: &WindowKey, sessions: &[SessionKey]) {
        let key_str = key.to_string();
        let mut catalog = lock(&self.catalog);
        for session in sessions {
            catalog.last_home.insert(session.id.clone(), key_str.clone());
        }
    }

    /// The window is gone: its key leaves the open set, and its slot and views go with it.
    pub(crate) fn close_window(&self, key: &WindowKey) {
        lock(&self.keys).close(key);
        let (survivor, slot) = {
            let mut registry = lock(&self.registry);
            let Some(slot) = registry.windows.remove(key) else { return };
            registry.release_quit_guard(key);
            registry.todos.retain(|_, owner| &owner.window != key);
            registry.views.retain(|_, owner| owner != key);
            let views = std::mem::take(&mut registry.views);
            registry.view_machines.retain(|view, _| views.contains_key(view));
            registry.views = views;
            if slot.kind.capabilities().hosts_sessions {
                registry.version += 1;
            }
            (registry.host(), slot)
        };
        self.placed(slot.placement);
        for event in slot.inbox {
            self.reassign(event);
        }
        if !slot.kind.capabilities().hosts_sessions {
            return;
        }
        let closed = key.to_string();
        {
            let mut catalog = lock(&self.catalog);
            match survivor {
                Some(next) => {
                    let next = next.to_string();
                    for home in catalog.last_home.values_mut().filter(|h| **h == closed) {
                        home.clone_from(&next);
                    }
                }
                None => catalog.last_home.retain(|_, home| *home != closed),
            }
        }
        self.advance_first_sends();
        self.wake_all(Some(key));
    }

    pub(crate) fn set_waker(&self, key: &WindowKey, waker: Waker) {
        if let Some(slot) = lock(&self.registry).windows.get_mut(key) {
            slot.waker = Some(waker);
        }
    }

    pub(crate) fn set_handle(&self, key: &WindowKey, handle: WindowHandle) {
        if let Some(slot) = lock(&self.registry).windows.get_mut(key) {
            slot.handle = Some(handle);
        }
    }

    /// The native window's number once the OS made it; never headless, but for a test's.
    pub fn window_number(&self, key: &WindowKey) -> Option<u32> {
        let registry = lock(&self.registry);
        let slot = registry.windows.get(key)?;
        slot.handle.as_ref().and_then(WindowHandle::window_number).or(slot.number_for_test)
    }

    /// Gives `key`'s window a native number, as the OS would once it made the window: headless windows have none.
    #[doc(hidden)]
    pub fn set_window_number_for_test(&self, key: &WindowKey, number: u32) {
        if let Some(slot) = lock(&self.registry).windows.get_mut(key) {
            slot.number_for_test = Some(number);
        }
    }

    /// While `held`, frames leave the backend's events queued: released, they fold after whatever input came between.
    #[doc(hidden)]
    pub fn hold_events_for_test(&self, held: bool) {
        self.held_for_test.store(held, Ordering::Relaxed);
    }

    /// Asks Rune to bring `key`'s window forward; false when it has no native handle (yet, or headless).
    pub fn focus(&self, key: &WindowKey) -> bool {
        let handle = {
            let mut registry = lock(&self.registry);
            registry.focus_asked = Some(key.clone());
            registry.windows.get(key).and_then(|slot| slot.handle.clone())
        };
        handle.inspect(WindowHandle::focus).is_some()
    }

    /// The window last asked to come forward.
    pub fn focus_asked(&self) -> Option<WindowKey> {
        lock(&self.registry).focus_asked.clone()
    }

    /// Whether `key`'s window has a native handle in this process.
    pub fn has_handle(&self, key: &WindowKey) -> bool {
        lock(&self.registry).windows.get(key).is_some_and(|slot| slot.handle.is_some())
    }

    pub(super) fn focused(&self, key: &WindowKey) {
        let mut registry = lock(&self.registry);
        registry.focus_seq += 1;
        let seq = registry.focus_seq;
        if let Some(slot) = registry.windows.get_mut(key) {
            slot.focus_seq = seq;
        }
    }

    pub fn last_focused(&self) -> Option<WindowKey> {
        lock(&self.registry).windows.iter().filter(|(_, s)| s.focus_seq > 0).max_by_key(|(_, s)| s.focus_seq).map(|(k, _)| k.clone())
    }

    /// Queues `event` for `key`'s window and wakes it; dropped when that window is closed.
    pub fn deliver(&self, key: &WindowKey, event: WindowEvent) {
        let waker = {
            let mut registry = lock(&self.registry);
            let Some(slot) = registry.windows.get_mut(key) else { return };
            slot.inbox.push(event);
            slot.waker.clone()
        };
        if let Some(wake) = waker {
            wake();
        }
    }

    /// A transcript view number for `window`: its `Transcript` and deltas arrive in that window's inbox.
    pub fn claim_view(&self, window: &WindowKey) -> u64 {
        let view = self.next_number();
        lock(&self.registry).views.insert(view, window.clone());
        view
    }

    /// A number no view, fork ask or new-session ask has had: a fork's or new session's answer names its ask.
    pub(super) fn next_number(&self) -> u64 {
        let mut registry = lock(&self.registry);
        registry.numbers += 1;
        registry.numbers
    }

    /// The last number handed out, so a test counts what was asked between two points.
    #[doc(hidden)]
    pub fn asks_for_test(&self) -> u64 {
        lock(&self.registry).numbers
    }

    /// Asks for a new session in `cwd` under `ask`; its first prompt chooses its CLI.
    pub(super) fn new_session(&self, machine: &MachineId, cwd: String, ask: u64) {
        lock(&self.catalog).asking(ask, machine.clone());
        self.send_on(machine, Command::NewSession { cwd, ask });
    }

    /// Asks This Mac's registry for `action`; the ask its answer comes under (`Data::answers`).
    pub(super) fn ask_project(&self, action: ProjectAction) -> u64 {
        let ask = self.next_number();
        self.send_on(&MachineId::Local, Command::Projects(ProjectsCommand::Act { ask, action }));
        ask
    }

    /// `by` left the new session `session`: unless a prompt went to it or another window shows it, nothing reaches it
    /// again. A sent one stays until the list holds it, since the user can open it again before then.
    pub(in crate::state) fn abandoned(&self, by: &WindowKey, session: &SessionId) {
        let shown = lock(&self.registry).windows.iter().any(|(key, slot)| key != by && slot.showing.as_ref() == Some(session));
        if !shown && lock(&self.catalog).forget_unsent(session) {
            self.wake_all(None);
        }
    }

    /// Wakes `key`'s window, so its next poll runs.
    pub(super) fn wake(&self, key: &WindowKey) {
        let waker = lock(&self.registry).windows.get(key).and_then(|slot| slot.waker.clone());
        if let Some(wake) = waker {
            wake();
        }
    }

    /// `view` is closed: its late events have no window to go to.
    pub fn release_view(&self, view: u64) {
        let mut registry = lock(&self.registry);
        registry.views.remove(&view);
        registry.view_machines.remove(&view);
    }

    /// Every configured remote's name, as the quit dialog lists the machines it leaves alone.
    pub(crate) fn remote_labels(&self) -> Vec<String> {
        lock(&self.catalog).remotes().map(|m| m.label.clone()).collect()
    }

    /// `key` names where its session lives before any list says, as a find hit or link on a remote does.
    pub(crate) fn locate(&self, key: &ccm_domain::SessionKey) {
        if lock(&self.catalog).locate(key) {
            self.wake_all(None);
        }
    }

    /// `view` reads `session` on the machine that lists it.
    pub(super) fn view_on(&self, view: u64, session: &SessionId) -> MachineId {
        let machine = lock(&self.catalog).machine_of(session);
        lock(&self.registry).view_machines.insert(view, machine.clone());
        machine
    }

    /// Global find for `window`: the backend answers finds in order, so the answer goes back to the window that asked.
    pub(super) fn global_find(&self, window: &WindowKey, query: String, page: u32) {
        lock(&self.registry).finds.push((window.clone(), query.clone(), page));
        self.send(Command::GlobalFind { query, page });
    }

    /// Saves the stored settings with `edit` applied, clamped; every window shows them before the backend answers, so
    /// two edits in one frame (a field's blur, then a press) both land. Nothing is saved before settings load, so a
    /// default never overwrites the file.
    pub(super) fn save_settings(&self, edit: impl FnOnce(&mut Config)) {
        let command = {
            let mut catalog = lock(&self.catalog);
            let Some(stored) = catalog.settings.clone() else { return };
            let mut next = Config::clone(&stored);
            edit(&mut next);
            let next = next.clamped();
            if next == *stored {
                return;
            }
            catalog.saving(next.clone());
            if next.sessions != stored.sessions { Command::SaveSessions(next.sessions) } else { Command::SaveDevice(next.device) }
        };
        self.send(command);
        self.wake_all(None);
    }

    /// Previews not yet known or asked: of `wanted` messages, or (`None`) of the bookmarks, asking again on `retry` those
    /// whose ask failed.
    pub(super) fn want_previews(&self, wanted: Option<Vec<(SessionId, Vec<String>)>>, retry: bool) {
        let asks = match wanted {
            Some(wanted) => lock(&self.catalog).ask_for(wanted, retry),
            None => lock(&self.catalog).ask_previews(retry),
        };
        for (session, messages) in asks {
            self.send(Command::MessagePreviews { session, messages });
        }
    }

    /// Reads of the image files `paths`, but those already being read (`Data::ask_pictures`); the catalog's picture
    /// version once they are asked.
    pub(super) fn want_pictures(
        &self,
        machine: Option<ccm_domain::MachineId>,
        paths: std::collections::BTreeSet<String>,
        again: Again,
    ) -> u64 {
        let (asks, version) = {
            let mut catalog = lock(&self.catalog);
            (catalog.ask_pictures(machine.clone(), paths, again), catalog.versions.pictures)
        };
        for path in asks {
            if let Some(id) = &machine {
                self.backend.send_to(id, Command::ReadImage { path });
            } else {
                self.send(Command::ReadAttachment { path });
            }
        }
        version
    }

    /// Reads of per-turn transcript images `keys` on `machine` (`Data::ask_turn_pictures`); the catalog's picture
    /// version once asked.
    pub(super) fn want_turn_pictures(
        &self,
        machine: ccm_domain::MachineId,
        keys: std::collections::BTreeSet<ccm_domain::backend::TurnImageKey>,
    ) -> u64 {
        let (asks, version) = {
            let mut catalog = lock(&self.catalog);
            (catalog.ask_turn_pictures(machine.clone(), keys), catalog.versions.pictures)
        };
        for key in asks {
            self.backend.send_to(&machine, Command::ReadTurnImage { key });
        }
        version
    }

    pub(crate) fn take_inbox(&self, window: &WindowKey) -> Vec<WindowEvent> {
        lock(&self.registry).windows.get_mut(window).map(|slot| std::mem::take(&mut slot.inbox)).unwrap_or_default()
    }

    /// The catalog, when any part changed since `seen`.
    pub(super) fn data_since(&self, seen: Versions) -> Option<Data> {
        let catalog = lock(&self.catalog);
        (catalog.versions != seen).then(|| catalog.clone())
    }

    /// Folds the backend's queued events into the catalog and delivers the ones addressed to a window.
    pub(crate) fn absorb(&self) {
        self.absorb_checking(None);
    }

    /// Folds the queue and reports whether it contained the expected event, even if the event left no visible change.
    #[doc(hidden)]
    pub fn absorb_checking(&self, expected: Option<&Event>) -> bool {
        if self.held_for_test.load(Ordering::Relaxed) {
            return false;
        }
        let events = self.backend.drain();
        let remote = self.backend.take_remote_viewed().into_iter().map(|(_, marks)| marks);
        let updates: Vec<_> = self.backend.take_viewed_update().into_iter().chain(remote).collect();
        if !updates.is_empty() {
            let mut catalog = lock(&self.catalog);
            for (id, at) in updates.into_iter().flatten() {
                catalog.view(&id, at);
            }
        }
        let observed = expected.is_some_and(|event| events.contains(event));
        if !events.is_empty() {
            self.fold(events);
        }
        observed
    }

    /// Folds `events` into the catalog, sends what the fold leaves to send, and delivers the ones addressed to a window.
    fn fold(&self, events: Vec<Event>) {
        let failed = |name: &str| events.iter().any(|e| matches!(e, Event::Failed { what, .. } if what == name));
        let (unsaved, unwritten) = (failed(SETTINGS_FAILURE), failed(META_FAILURE));
        let sender = |event: &Event| match event {
            Event::MachineEvent { machine, .. } => machine.clone(),
            _ => MachineId::Local,
        };
        let addressed: Vec<(MachineId, Event)> = {
            let mut catalog = lock(&self.catalog);
            catalog.now_ms = self.now_ms();
            if catalog.versions.sessions == 0 && events.iter().any(|e| matches!(e, Event::Sessions(_))) {
                catalog.viewed = Arc::new(self.backend.viewed());
            }
            events.into_iter().filter_map(|e| Some((sender(&e), catalog.absorb(e)?))).collect()
        };
        self.chat_absorbed();
        self.send_writes();
        let named = lock(&self.catalog).take_named();
        for (session, title) in named {
            self.edit_meta(MetaCommand::SetAlias { session, alias: Some(title) });
        }
        // Every window shows what it asked to save; what the file holds replaces it.
        if unsaved {
            self.send(Command::LoadSettings);
        }
        if unwritten {
            self.edit_meta(MetaCommand::Load);
        }
        for (machine, event) in addressed {
            let routed = lock(&self.registry).route(&machine, event);
            if let Some((to, event)) = routed {
                self.deliver(&to, event);
            }
        }
        self.advance_first_sends();
    }
}

mod chat;
mod first_send;
mod route;
mod routing;
mod todos;
pub use todos::{Named, TodoCatalog};

#[cfg(test)]
mod tests;
