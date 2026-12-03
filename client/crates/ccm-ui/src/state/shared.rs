//! What every window of the app shares: the backend, the window keys, the catalog of what the backend reported, and
//! the window registry: each open window's inbox for the events addressed to it (links, transcripts, its global finds'
//! answers), its waker and its native handle, so any window can wake, address or focus any other. Whichever window
//! polls first drains the backend; each window then copies the catalog parts it has not seen and takes its own inbox.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ccm_core::{Backend, Command, Event, Waker};
use ccm_domain::backend::{Config, FindPage, MetaCommand, Transcript, TranscriptDelta};
use ccm_domain::{BlockReason, SessionId, WindowKey, WindowKeys};
use rune::WindowHandle;

use super::catalog::{Data, META_FAILURE, SETTINGS_FAILURE, Versions};

/// An event for one window.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowEvent {
    /// A link to show `session`: here, or in a window this one opens when the router named none.
    OpenSession {
        session: SessionId,
        new_window: bool,
    },
    LinkRefused {
        url: String,
        reason: String,
    },
    /// Another window's Open tab switched here to show `session`.
    Show {
        session: SessionId,
    },
    /// A quit another window was asked for is blocked: this window, focused last, asks about it.
    AskQuit(BlockReason),
    Transcript {
        view: u64,
        transcript: Box<Transcript>,
    },
    TranscriptDelta {
        view: u64,
        delta: TranscriptDelta,
    },
    /// A page of this window's global find.
    FindResults(FindPage),
    /// This window's global find had errors and never ran.
    FindRefused(Vec<String>),
}

pub struct Shared {
    backend: Arc<dyn Backend>,
    keys: Mutex<WindowKeys>,
    catalog: Mutex<Data>,
    registry: Mutex<Registry>,
    /// The first window's setup asked for the list, the settings and the meta.
    loaded: AtomicBool,
    /// The user's home folder, which `~` in a typed or configured folder means.
    home: Option<String>,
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
}

#[derive(Default)]
struct Registry {
    windows: BTreeMap<WindowKey, Slot>,
    /// Which window opened each transcript view.
    views: BTreeMap<u64, WindowKey>,
    next_view: u64,
    /// Global finds in flight, oldest first: the window that asked, the query and the page.
    finds: Vec<(WindowKey, String, u32)>,
    last_focused: Option<WindowKey>,
    /// The window last asked to come forward, whether or not it has a native handle to do it with.
    focus_asked: Option<WindowKey>,
    /// A count of changes to which windows are open, which every Open tab counts and labels its hosts by.
    version: u64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub fn new(backend: Arc<dyn Backend>) -> Arc<Shared> {
        Arc::new(Shared {
            backend,
            keys: Mutex::new(WindowKeys::new()),
            catalog: Mutex::new(Data::default()),
            registry: Mutex::new(Registry::default()),
            loaded: AtomicBool::new(false),
            home: std::env::home_dir().map(|h| h.display().to_string()),
        })
    }

    pub fn send(&self, command: Command) {
        self.backend.send(command);
    }

    pub(crate) fn backend(&self) -> &dyn Backend {
        &*self.backend
    }

    pub fn home(&self) -> Option<&str> {
        self.home.as_deref()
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

    /// Wakes every window's view but `but`'s.
    fn wake_all(&self, but: Option<&WindowKey>) {
        let wakers: Vec<Waker> =
            lock(&self.registry).windows.iter().filter(|(k, _)| Some(*k) != but).filter_map(|(_, slot)| slot.waker.clone()).collect();
        wakers.iter().for_each(|wake| wake());
    }

    /// Sends a meta load or write: every window shows the write at once, so a second edit before the answer builds on
    /// the first rather than on the stored document.
    pub(super) fn edit_meta(&self, command: MetaCommand) {
        lock(&self.catalog).sending_meta(&command);
        self.send(Command::Meta(command));
        self.wake_all(None);
    }

    /// Every open window's key, oldest first.
    pub fn open_keys(&self) -> Vec<WindowKey> {
        lock(&self.keys).open_keys().cloned().collect()
    }

    /// The first call asks the backend for the session list, the settings and the meta; later windows read the catalog.
    pub(super) fn load_once(&self) {
        if !self.loaded.swap(true, Ordering::SeqCst) {
            self.send(Command::LoadSessions);
            self.send(Command::LoadSettings);
            self.edit_meta(MetaCommand::Load);
        }
    }

    /// A new window's key, with a slot from now on, opening to show `session`.
    pub(crate) fn open_window(&self, label: &str, session: Option<SessionId>) -> WindowKey {
        let key = lock(&self.keys).open(label);
        let mut registry = lock(&self.registry);
        registry.windows.insert(key.clone(), Slot { opened_for: session, ..Slot::default() });
        registry.version += 1;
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

    /// The window is gone: its key leaves the open set, and its slot and views go with it.
    pub(super) fn close_window(&self, key: &WindowKey) {
        lock(&self.keys).close(key);
        {
            let mut registry = lock(&self.registry);
            registry.windows.remove(key);
            registry.views.retain(|_, owner| owner != key);
            if registry.last_focused.as_ref() == Some(key) {
                registry.last_focused = None;
            }
            registry.version += 1;
        }
        self.wake_all(Some(key));
    }

    pub(super) fn set_waker(&self, key: &WindowKey, waker: Waker) {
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
        if registry.windows.contains_key(key) {
            registry.last_focused = Some(key.clone());
        }
    }

    /// The open window focused most recently.
    pub fn last_focused(&self) -> Option<WindowKey> {
        lock(&self.registry).last_focused.clone()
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
        let mut registry = lock(&self.registry);
        registry.next_view += 1;
        let view = registry.next_view;
        registry.views.insert(view, window.clone());
        view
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
        let next = {
            let mut catalog = lock(&self.catalog);
            let Some(stored) = catalog.settings.clone() else { return };
            let mut next = Config::clone(&stored);
            edit(&mut next);
            let next = next.clamped();
            if next == *stored {
                return;
            }
            catalog.saving(next.clone());
            next
        };
        self.send(Command::SaveSettings(next));
        self.wake_all(None);
    }

    /// Asks for the previews of every listed session's bookmarks the catalog has none of, and on `retry` those whose ask
    /// failed.
    pub(super) fn want_previews(&self, retry: bool) {
        let asks = lock(&self.catalog).ask_previews(retry);
        for (session, messages) in asks {
            self.send(Command::MessagePreviews { session, messages });
        }
    }

    pub(super) fn take_inbox(&self, window: &WindowKey) -> Vec<WindowEvent> {
        lock(&self.registry).windows.get_mut(window).map(|slot| std::mem::take(&mut slot.inbox)).unwrap_or_default()
    }

    /// The catalog, when any part changed since `seen`.
    pub(super) fn data_since(&self, seen: Versions) -> Option<Data> {
        let catalog = lock(&self.catalog);
        (catalog.versions != seen).then(|| catalog.clone())
    }

    /// Folds the backend's queued events into the catalog and delivers the ones addressed to a window.
    pub(super) fn absorb(&self) {
        let events = self.backend.drain();
        if events.is_empty() {
            return;
        }
        let failed = |name: &str| events.iter().any(|e| matches!(e, Event::Failed { what, .. } if what == name));
        let (unsaved, unwritten) = (failed(SETTINGS_FAILURE), failed(META_FAILURE));
        let addressed: Vec<Event> = {
            let mut catalog = lock(&self.catalog);
            events.into_iter().filter_map(|e| catalog.absorb(e)).collect()
        };
        // Every window shows what it asked to save; what the file holds replaces it.
        if unsaved {
            self.send(Command::LoadSettings);
        }
        if unwritten {
            self.edit_meta(MetaCommand::Load);
        }
        let oldest = self.open_keys().into_iter().next();
        for event in addressed {
            let routed = lock(&self.registry).route(event, oldest.as_ref());
            if let Some((to, event)) = routed {
                self.deliver(&to, event);
            }
        }
    }
}

impl Registry {
    /// A link goes to the window the router named, or to the oldest open window (which opens a new one when none was
    /// named); a refused link to the window focused last; a transcript event to the window that opened its view; a find's
    /// answer to the window that asked (a refusal names no query, so it answers the oldest find).
    fn route(&mut self, event: Event, oldest: Option<&WindowKey>) -> Option<(WindowKey, WindowEvent)> {
        let (to, event) = match event {
            Event::OpenSession { window, session } => {
                let named = window.as_deref().and_then(WindowKey::parse).filter(|k| self.windows.contains_key(k));
                let new_window = window.is_none();
                (named.or_else(|| oldest.cloned()), WindowEvent::OpenSession { session, new_window })
            }
            Event::LinkRefused { url, reason } => {
                (self.last_focused.clone().or_else(|| oldest.cloned()), WindowEvent::LinkRefused { url, reason })
            }
            Event::Transcript { view, transcript } => {
                (self.views.get(&view).cloned(), WindowEvent::Transcript { view, transcript: Box::new(transcript) })
            }
            Event::TranscriptDelta { view, delta } => (self.views.get(&view).cloned(), WindowEvent::TranscriptDelta { view, delta }),
            Event::FindResults(page) => {
                let at = self.finds.iter().position(|(_, query, p)| *query == page.query && *p == page.page)?;
                (Some(self.finds.remove(at).0), WindowEvent::FindResults(page))
            }
            Event::FindRefused { errors } => {
                let asked = (!self.finds.is_empty()).then(|| self.finds.remove(0).0);
                (asked, WindowEvent::FindRefused(errors))
            }
            _ => return None,
        };
        Some((to?, event))
    }
}

#[cfg(test)]
mod tests;
