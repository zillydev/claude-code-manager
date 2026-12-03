//! The multi-window router: every open window by its `WindowKey`, the OS window number each one reports, which session
//! each shows, which window owns each session's host and which was focused last. From that it routes
//! `claude-code-manager://` links to a window and answers the ⌘W / ⌘Q guard. Time is passed in (`now_ms`).
//!
//! The UI mints window keys (one `WindowKeys` for the app) and the router only learns them, so there is a single nonce
//! issuer; the core reads the contract's `label#nonce` strings back with `WindowKey::parse`.

use std::collections::{BTreeMap, BTreeSet};

use crate::session::{SessionId, SessionState};
use crate::window::{CloseDecision, WindowKey, close_decision};

/// A link for the session the last handled link named, this soon after it, is dropped: macOS can deliver a launch
/// link twice.
pub const REPEAT_WINDOW_MS: u64 = 2_000;

/// What the router hears from the windows, the host manager and the OS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouterInput {
    /// `Command::WindowOpened`: the window is open, with its OS number (`WindowHandle::window_number()`) once known. A
    /// repeat for an open window only updates the number; a key that closed, or a nonce another label holds, is ignored.
    Opened {
        window: WindowKey,
        window_number: Option<i64>,
    },
    /// The window's view can take a link now; a link waiting for it is delivered.
    Listening {
        window: WindowKey,
    },
    Focused {
        window: WindowKey,
    },
    /// The window shows `session`, or no session.
    Shows {
        window: WindowKey,
        session: Option<SessionId>,
    },
    /// The window is gone; the hosts it owned are released.
    Closed {
        window: WindowKey,
    },
    /// A host started for `session` from `owner`; a later start from another window moves the ownership there.
    HostStarted {
        session: SessionId,
        owner: WindowKey,
    },
    /// The driver's run state for a hosted session (never a status poll's verdict).
    HostRun {
        session: SessionId,
        run: SessionState,
    },
    HostEnded {
        session: SessionId,
    },
    /// The OS opened a link to `session` at `now_ms`.
    Link {
        session: SessionId,
        now_ms: u64,
    },
}

/// What the core does after a step, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouterEffect {
    /// `Event::OpenSession`: unminimize, show and focus `window` and show `session` in it; `None` opens a new window
    /// showing it, since no window is open.
    OpenSession { window: Option<WindowKey>, session: SessionId },
    /// Tear down the hosts of `sessions`: `window`, their owner, has closed (or closed before its host start arrived).
    ReleaseHosts { window: WindowKey, sessions: Vec<SessionId> },
}

/// Whose hosts a close would end: one window's (⌘W, the close button) or every window's (⌘Q).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardScope<'a> {
    Window(&'a WindowKey),
    App,
}

#[derive(Clone, Debug, Default)]
struct WindowEntry {
    window_number: Option<i64>,
    shows: Option<SessionId>,
    listening: bool,
}

#[derive(Clone, Debug)]
struct Host {
    owner: WindowKey,
    run: SessionState,
}

/// The app-wide window table. Inputs naming a window that is not open (a late callback after a close) are ignored.
#[derive(Debug, Default)]
pub struct Router {
    windows: BTreeMap<WindowKey, WindowEntry>,
    /// Nonces of closed windows: a late `Opened` for one never brings it back.
    retired: BTreeSet<u64>,
    hosts: BTreeMap<SessionId, Host>,
    last_focused: Option<WindowKey>,
    /// One link waits at a time; a newer distinct link replaces it.
    pending: Option<SessionId>,
    last_link: Option<(SessionId, u64)>,
}

impl Router {
    /// A router with no windows, hosts or links.
    pub fn new() -> Router {
        Router::default()
    }

    /// Applies one input and returns what the core must do about it.
    pub fn step(&mut self, input: RouterInput) -> Vec<RouterEffect> {
        let mut effects = Vec::new();
        match input {
            RouterInput::Opened { window, window_number } => self.opened(window, window_number),
            RouterInput::Listening { window } => self.with_window(&window, |w| w.listening = true),
            RouterInput::Focused { window } => {
                if self.windows.contains_key(&window) {
                    self.last_focused = Some(window);
                }
            }
            RouterInput::Shows { window, session } => self.with_window(&window, |w| w.shows = session),
            RouterInput::Closed { window } => self.close(&window, &mut effects),
            RouterInput::HostStarted { session, owner } => {
                if self.windows.contains_key(&owner) {
                    self.hosts.insert(session, Host { owner, run: SessionState::Idle });
                } else {
                    // Its window closed first: nothing would ever guard or release this host, so it goes now.
                    effects.push(RouterEffect::ReleaseHosts { window: owner, sessions: vec![session] });
                }
            }
            RouterInput::HostRun { session, run } => {
                if let Some(host) = self.hosts.get_mut(&session) {
                    host.run = run;
                }
            }
            RouterInput::HostEnded { session } => {
                self.hosts.remove(&session);
            }
            RouterInput::Link { session, now_ms } => {
                if self.is_repeat(&session, now_ms) {
                    return effects;
                }
                self.last_link = Some((session.clone(), now_ms));
                self.pending = Some(session);
            }
        }
        self.deliver(&mut effects);
        effects
    }

    fn opened(&mut self, key: WindowKey, window_number: Option<i64>) {
        let clash = self.windows.keys().any(|k| k.nonce() == key.nonce() && k != &key);
        if self.retired.contains(&key.nonce()) || clash {
            return;
        }
        let entry = self.windows.entry(key).or_default();
        entry.window_number = window_number.or(entry.window_number);
    }

    fn with_window(&mut self, key: &WindowKey, f: impl FnOnce(&mut WindowEntry)) {
        if let Some(entry) = self.windows.get_mut(key) {
            f(entry);
        }
    }

    fn close(&mut self, key: &WindowKey, effects: &mut Vec<RouterEffect>) {
        if self.windows.remove(key).is_none() {
            return;
        }
        self.retired.insert(key.nonce());
        if self.last_focused.as_ref() == Some(key) {
            self.last_focused = None;
        }
        let released: Vec<SessionId> = self.hosts.iter().filter(|(_, h)| &h.owner == key).map(|(id, _)| id.clone()).collect();
        for id in &released {
            self.hosts.remove(id);
        }
        if !released.is_empty() {
            effects.push(RouterEffect::ReleaseHosts { window: key.clone(), sessions: released });
        }
    }

    fn is_repeat(&self, session: &SessionId, now_ms: u64) -> bool {
        self.last_link.as_ref().is_some_and(|(last, at)| last == session && now_ms.saturating_sub(*at) < REPEAT_WINDOW_MS)
    }

    /// Hands the pending link to its window once that window listens; until then it waits, and is re-routed on every
    /// step, so a window closing or another starting to show the session moves it. With no window open it goes to a
    /// new one.
    fn deliver(&mut self, effects: &mut Vec<RouterEffect>) {
        let Some(session) = self.pending.clone() else { return };
        let target = self.route(&session).cloned();
        if target.as_ref().is_none_or(|t| self.windows.get(t).is_some_and(|w| w.listening)) {
            self.pending = None;
            effects.push(RouterEffect::OpenSession { window: target, session });
        }
    }

    /// The open windows, `main` first, then oldest first.
    pub fn windows(&self) -> impl Iterator<Item = &WindowKey> {
        let mut keys: Vec<&WindowKey> = self.windows.keys().collect();
        keys.sort_by_key(|k| (!k.is_main(), k.nonce()));
        keys.into_iter()
    }

    /// Where a link to `session` goes: the window showing it, else its host's owner, else the last focused window,
    /// else any (`main` first); `None` when no window is open.
    pub fn route(&self, session: &SessionId) -> Option<&WindowKey> {
        let live = |k: &&WindowKey| self.windows.contains_key(*k);
        self.windows()
            .find(|k| self.windows.get(*k).is_some_and(|w| w.shows.as_ref() == Some(session)))
            .or_else(|| self.hosts.get(session).map(|h| &h.owner).filter(live))
            .or_else(|| self.last_focused.as_ref().filter(live))
            .or_else(|| self.windows().next())
    }

    /// The link waiting for its window to listen.
    pub fn pending_link(&self) -> Option<&SessionId> {
        self.pending.as_ref()
    }

    /// The open window focused most recently.
    pub fn last_focused(&self) -> Option<&WindowKey> {
        self.last_focused.as_ref()
    }

    /// The session `window` shows.
    pub fn shows(&self, window: &WindowKey) -> Option<&SessionId> {
        self.windows.get(window).and_then(|w| w.shows.as_ref())
    }

    /// The window owning `session`'s host.
    pub fn host_owner(&self, session: &SessionId) -> Option<&WindowKey> {
        self.hosts.get(session).map(|h| &h.owner)
    }

    /// The OS window number of an open window, once it reported one.
    pub fn window_number(&self, window: &WindowKey) -> Option<i64> {
        self.windows.get(window).and_then(|w| w.window_number)
    }

    /// `session-status.json`'s `window` for `session`: the number of the window owning its host.
    pub fn status_window(&self, session: &SessionId) -> Option<i64> {
        self.host_owner(session).and_then(|owner| self.window_number(owner))
    }

    /// Every hosted session with its owner and the driver's run state.
    pub fn hosts(&self) -> impl Iterator<Item = (&SessionId, &WindowKey, SessionState)> {
        self.hosts.iter().map(|(id, h)| (id, &h.owner, h.run))
    }

    /// Whether a close may go ahead: blocked while a session whose host is in scope is running or awaiting input.
    pub fn guard(&self, scope: GuardScope<'_>) -> CloseDecision {
        close_decision(
            self.hosts
                .iter()
                .filter(|(_, h)| matches!(scope, GuardScope::App) || GuardScope::Window(&h.owner) == scope)
                .map(|(id, h)| (id, h.run)),
        )
    }

    /// The window that asks before a blocked quit: the last focused, else `main`, else the oldest.
    pub fn quit_prompt_window(&self) -> Option<&WindowKey> {
        self.last_focused.as_ref().or_else(|| self.windows().next())
    }
}

#[cfg(test)]
mod proptests;
#[cfg(test)]
mod tests;
