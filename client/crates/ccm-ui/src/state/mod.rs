//! One window's state, and the parts every window shares: the backend, the window keys and the
//! session catalog. Backend events reach the UI thread through `setup`'s waker and `poll`'s drain.

mod hooks;
mod windows;

use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use ccm_core::{Backend, Command, Event};
use ccm_domain::{SessionId, SessionRow, SessionState, WindowKey, WindowKeys};
use rune::{Tx, WindowHandle};
use rune_kit::diff::{DiffState, FileDiff};

pub use hooks::{close_request, on_close, on_quit, open_url, quit_request};
pub use windows::OpenedWindow;

/// What every window of the app shares.
pub struct Shared {
    backend: Arc<dyn Backend>,
    keys: Mutex<WindowKeys>,
    catalog: Mutex<Catalog>,
}

/// The sessions as the backend last reported them; `version` grows with each report, so a window
/// knows whether what it shows is current.
#[derive(Default)]
struct Catalog {
    version: u64,
    rows: Vec<SessionRow>,
    error: Option<String>,
}

impl Shared {
    pub fn new(backend: Arc<dyn Backend>) -> Arc<Shared> {
        Arc::new(Shared { backend, keys: Mutex::new(WindowKeys::new()), catalog: Mutex::new(Catalog::default()) })
    }

    pub(crate) fn keys(&self) -> std::sync::MutexGuard<'_, WindowKeys> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn catalog(&self) -> std::sync::MutexGuard<'_, Catalog> {
        self.catalog.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Folds the backend's queued events into the catalog. Whichever window polls first drains them.
    fn absorb(&self) {
        let events = self.backend.drain();
        if events.is_empty() {
            return;
        }
        let mut catalog = self.catalog();
        for event in events {
            match event {
                Event::Sessions(rows) => {
                    catalog.rows = rows;
                    catalog.error = None;
                }
                Event::Failed { what, error } => catalog.error = Some(format!("{what}: {error}")),
                // The shell shows only the session list; the other views come with their own phases.
                _ => continue,
            }
            catalog.version += 1;
        }
    }
}

/// Where a link the app was opened with led.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkOutcome {
    Opened(SessionId),
    /// The link was refused; the text says why.
    Refused(String),
}

pub struct State {
    shared: Arc<Shared>,
    key: WindowKey,
    /// This window's native handle: set by `on_ready` for the main window and by `open_window`'s caller
    /// for the others. Headless runs and in-process tests have none until a handle is given.
    own: Arc<OnceLock<WindowHandle>>,
    window_number: Option<u32>,
    seen: u64,
    rows: Vec<SessionRow>,
    load_error: Option<String>,
    selected: Option<SessionId>,
    opened: Vec<OpenedWindow>,
    focused: Option<WindowKey>,
    close_notice: Option<String>,
    link: Option<LinkOutcome>,
    changes: DiffState,
}

impl State {
    /// The first window, keyed `main#<nonce>`, whose handle arrives in `own` once it is on screen.
    pub fn main(shared: Arc<Shared>, own: Arc<OnceLock<WindowHandle>>) -> State {
        let key = shared.keys().open("main");
        State::with_key(shared, key, own)
    }

    fn with_key(shared: Arc<Shared>, key: WindowKey, own: Arc<OnceLock<WindowHandle>>) -> State {
        State {
            shared,
            key,
            own,
            window_number: None,
            seen: 0,
            rows: Vec::new(),
            load_error: None,
            selected: None,
            opened: Vec::new(),
            focused: None,
            close_notice: None,
            link: None,
            changes: DiffState::default(),
        }
    }

    pub fn key(&self) -> &WindowKey {
        &self.key
    }

    pub fn window_number(&self) -> Option<u32> {
        self.window_number
    }

    pub fn rows(&self) -> &[SessionRow] {
        &self.rows
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    pub fn selected(&self) -> Option<&SessionRow> {
        let id = self.selected.as_ref()?;
        self.rows.iter().find(|r| &r.id == id)
    }

    pub fn close_notice(&self) -> Option<&str> {
        self.close_notice.as_deref()
    }

    pub fn link(&self) -> Option<&LinkOutcome> {
        self.link.as_ref()
    }

    /// The windows this one opened, oldest first.
    pub fn opened(&self) -> &[OpenedWindow] {
        &self.opened
    }

    /// Every open window's key across the app, oldest first.
    pub fn open_window_keys(&self) -> Vec<WindowKey> {
        self.shared.keys().open_keys().cloned().collect()
    }

    /// The window a focus request last went to.
    pub fn focused(&self) -> Option<&WindowKey> {
        self.focused.as_ref()
    }

    /// The list's change since the previous load, for the diff view.
    pub fn changes(&self) -> &DiffState {
        &self.changes
    }

    pub fn changes_mut(&mut self) -> &mut DiffState {
        &mut self.changes
    }

    /// The sessions this window hosts: the ones it lists.
    pub fn hosted(&self) -> impl Iterator<Item = (&SessionId, SessionState)> {
        self.rows.iter().map(|r| (&r.id, r.state))
    }

    /// Stops the backend: `on_quit` calls it in every open window, so `Backend::shutdown` is idempotent.
    pub fn shutdown(&mut self) {
        self.shared.backend.shutdown();
    }

    pub fn select(&mut self, id: &SessionId) {
        self.selected = Some(id.clone());
    }

    /// Takes the latest catalog and native window number; true when the view must run again.
    fn refresh(&mut self) -> bool {
        self.shared.absorb();
        let number = self.own.get().and_then(WindowHandle::window_number);
        let mut changed = number != self.window_number;
        self.window_number = number;
        let catalog = self.shared.catalog();
        if catalog.version != self.seen {
            self.changes = DiffState::new(vec![list_change(&self.rows, &catalog.rows)]);
            self.rows = catalog.rows.clone();
            self.load_error = catalog.error.clone();
            self.seen = catalog.version;
            changed = true;
        }
        changed
    }
}

/// The list's titles before and after a load, one per line, as a diff of `sessions.txt`.
fn list_change(old: &[SessionRow], new: &[SessionRow]) -> FileDiff {
    let lines = |rows: &[SessionRow]| rows.iter().map(|r| format!("{}\n", r.title)).collect::<String>();
    FileDiff::from_texts("sessions.txt", &lines(old), &lines(new))
}

/// `AppSpec::setup`: every window wakes on backend events, and the first asks for the session list.
pub fn setup(s: &mut State, waker: rune::Waker) {
    s.shared.backend.add_waker(waker);
    if s.shared.catalog().version == 0 {
        s.shared.backend.send(Command::LoadSessions);
    }
}

/// `AppSpec::poll`, at the start of every frame.
pub fn poll(s: &mut State, _now: f64, _tx: &mut Tx) -> bool {
    s.refresh()
}
