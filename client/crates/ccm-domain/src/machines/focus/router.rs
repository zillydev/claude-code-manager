//! The multi-window router: every open window by its `WindowKey`, the OS window number each one reports, which session
//! each shows, each hosted session's home window and which window was focused last. From that it routes
//! `claude-code-manager://` links to a window, names the window `session-status.json` badges each host on, and answers
//! the ⌘W / ⌘Q guard. Time is passed in (`now_ms`).
//!
//! A host's home is soft: any window drives it. The home is the window that last sent to it or answered it (never one
//! that only shows it); a closing window's hosts move to the window that remains, and only the last window's close or the
//! quit ends them.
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
    /// The window is gone: its hosts move home to a remaining window, or, when it was the last, are released.
    Closed {
        window: WindowKey,
    },
    /// A host started for `session` on a send from `window`, its home.
    HostStarted {
        session: SessionId,
        window: WindowKey,
    },
    /// A restored window claims a still-live host after an update restart, keeping its current run state.
    HostClaimed {
        session: SessionId,
        window: WindowKey,
        run: SessionState,
    },
    /// A restored window claims the last home of an ended session (e.g. cold unread) without marking it live.
    RememberHome {
        session: SessionId,
        window: WindowKey,
    },
    /// `window` sent to or answered `session`'s running host: it becomes the host's home.
    HostTouched {
        session: SessionId,
        window: WindowKey,
    },
    /// The driver's run state for a hosted session (never a status poll's verdict).
    HostRun {
        session: SessionId,
        run: SessionState,
    },
    /// A session moved to its CLI's canonical id; its live or remembered home moves with it.
    HostRekeyed {
        from: SessionId,
        to: SessionId,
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
    /// Tear down the hosts of `sessions`: `window`, the last one open, has closed (or closed before its host start
    /// arrived).
    ReleaseHosts { window: WindowKey, sessions: Vec<SessionId> },
}

/// What a close would end: one window (⌘W, the close button), which ends hosts only when it is the last, or the app (⌘Q).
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
    /// Always an open window: a close moves it.
    home_window: WindowKey,
    run: SessionState,
}

/// The app-wide window table. Inputs naming a window that is not open (a late callback after a close) are ignored.
#[derive(Debug, Default)]
pub struct Router {
    windows: BTreeMap<WindowKey, WindowEntry>,
    /// Nonces of closed windows: a late `Opened` for one never brings it back.
    retired: BTreeSet<u64>,
    hosts: BTreeMap<SessionId, Host>,
    /// Last home window of sessions whose host ended, so unread Space badges survive idle reaps.
    last_home: BTreeMap<SessionId, WindowKey>,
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
            RouterInput::HostStarted { session, window } => {
                self.last_home.remove(&session);
                // With no window to hold it, nothing would ever guard this host, so it goes.
                match self.home_for(&window).cloned() {
                    Some(home_window) => drop(self.hosts.insert(session, Host { home_window, run: SessionState::Idle })),
                    None => effects.push(RouterEffect::ReleaseHosts { window, sessions: vec![session] }),
                }
            }
            RouterInput::HostClaimed { session, window, run } => {
                if let Some(home_window) = self.home_for(&window).cloned() {
                    self.last_home.remove(&session);
                    self.hosts.insert(session, Host { home_window, run });
                }
            }
            RouterInput::RememberHome { session, window } => {
                if !self.hosts.contains_key(&session)
                    && let Some(home_window) = self.home_for(&window).cloned()
                {
                    self.last_home.insert(session, home_window);
                }
            }
            RouterInput::HostTouched { session, window } => {
                if self.windows.contains_key(&window)
                    && let Some(host) = self.hosts.get_mut(&session)
                {
                    host.home_window = window;
                }
            }
            RouterInput::HostRun { session, run } => {
                if let Some(host) = self.hosts.get_mut(&session) {
                    host.run = run;
                }
            }
            RouterInput::HostRekeyed { from, to } => {
                if let Some(host) = self.hosts.remove(&from) {
                    self.last_home.remove(&to);
                    self.hosts.insert(to, host);
                } else if let Some(home) = self.last_home.remove(&from) {
                    self.last_home.insert(to, home);
                }
            }
            RouterInput::HostEnded { session } => {
                if let Some(host) = self.hosts.remove(&session) {
                    self.last_home.insert(session, host.home_window);
                }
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
        if let Some(survivor) = self.fallback().cloned() {
            for host in self.hosts.values_mut().filter(|h| &h.home_window == key) {
                host.home_window = survivor.clone();
            }
            for home in self.last_home.values_mut().filter(|h| *h == key) {
                *home = survivor.clone();
            }
            return;
        }
        self.last_home.clear();
        let released: Vec<SessionId> = std::mem::take(&mut self.hosts).into_keys().collect();
        if !released.is_empty() {
            effects.push(RouterEffect::ReleaseHosts { window: key.clone(), sessions: released });
        }
    }

    /// Where a host `window` drives lives: `window` while it is open; once it closed, the window its hosts moved to (a
    /// send can reach the core just after its window's close did); `None` for a window never opened, or none left open.
    pub fn home_for<'a>(&'a self, window: &'a WindowKey) -> Option<&'a WindowKey> {
        if self.windows.contains_key(window) {
            Some(window)
        } else if self.retired.contains(&window.nonce()) {
            self.fallback()
        } else {
            None
        }
    }

    /// The window that takes over when another goes: the last focused, else a numbered window (`main`, then oldest),
    /// else `main`, else the oldest.
    fn fallback(&self) -> Option<&WindowKey> {
        self.last_focused.as_ref().or_else(|| self.windows().find(|k| self.window_number(k).is_some())).or_else(|| self.windows().next())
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

    /// Where a link to `session` goes: the window showing it, else its host's home, else the last focused window, else
    /// `main`, else the oldest; `None` when no window is open.
    pub fn route(&self, session: &SessionId) -> Option<&WindowKey> {
        self.windows()
            .find(|k| self.windows.get(*k).is_some_and(|w| w.shows.as_ref() == Some(session)))
            .or_else(|| self.home_window(session))
            .or_else(|| self.fallback())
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

    /// The home window of `session`'s host; `None` while no host runs.
    pub fn home_window(&self, session: &SessionId) -> Option<&WindowKey> {
        self.hosts.get(session).map(|h| &h.home_window)
    }

    /// The OS window number of an open window, once it reported one.
    pub fn window_number(&self, window: &WindowKey) -> Option<i64> {
        self.windows.get(window).and_then(|w| w.window_number)
    }

    /// `session-status.json`'s `window` for `session`: its live host's home window, else its remembered home after its
    /// host ended, else a numbered window currently showing it.
    pub fn status_window(&self, session: &SessionId) -> Option<i64> {
        if let Some(home) = self.home_window(session) {
            return self.window_number(home);
        }
        self.last_home.get(session).and_then(|home| self.window_number(home)).or_else(|| {
            self.windows()
                .filter(|k| self.windows.get(*k).is_some_and(|w| w.shows.as_ref() == Some(session)))
                .find_map(|k| self.window_number(k))
        })
    }

    /// OS window numbers for non-hosted sessions the router can place on a Space: ended hosts' remembered homes, and
    /// sessions currently shown in a numbered window.
    pub fn status_windows(&self) -> BTreeMap<SessionId, i64> {
        let mut out = BTreeMap::new();
        for window in self.windows() {
            if let Some(entry) = self.windows.get(window)
                && let Some(number) = entry.window_number
                && let Some(session) = &entry.shows
                && !self.hosts.contains_key(session)
            {
                out.entry(session.clone()).or_insert(number);
            }
        }
        for (session, home) in &self.last_home {
            if !self.hosts.contains_key(session)
                && let Some(number) = self.window_number(home)
            {
                out.insert(session.clone(), number);
            }
        }
        out
    }

    /// Every hosted session with its home window and the driver's run state.
    pub fn hosts(&self) -> impl Iterator<Item = (&SessionId, &WindowKey, SessionState)> {
        self.hosts.iter().map(|(id, h)| (id, &h.home_window, h.run))
    }

    /// Whether a close may go ahead: blocked while a host it would end is running or awaiting input. A window ends
    /// hosts only when no other window stays open to take them.
    pub fn guard(&self, scope: GuardScope<'_>) -> CloseDecision {
        if let GuardScope::Window(key) = scope
            && self.windows.keys().any(|k| k != key)
        {
            return CloseDecision::Allow;
        }
        close_decision(self.hosts.iter().map(|(id, h)| (id, h.run)))
    }

    /// The window that asks before a blocked quit: the last focused, else `main`, else the oldest.
    pub fn quit_prompt_window(&self) -> Option<&WindowKey> {
        self.fallback()
    }
}

#[cfg(test)]
mod proptests;
#[cfg(test)]
mod tests;
