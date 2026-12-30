//! The multi-window router's pure parts: keys that stay unique per window instance, and whether a
//! window may close given the sessions it hosts.

use std::collections::BTreeSet;
use std::fmt;

use crate::session::{SessionId, SessionState};

/// One window instance: a label saying what it is for (`main`, `window`, a session) and a nonce no
/// other instance ever had, so a label reused after its window closed still names a new window.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowKey {
    label: String,
    nonce: u64,
}

/// The bootstrap window's label; link routing and the quit prompt prefer it.
pub const MAIN_LABEL: &str = "main";

impl WindowKey {
    /// What the window is for; several instances may share it over time.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// This instance's number, unique among every key ever issued.
    pub fn nonce(&self) -> u64 {
        self.nonce
    }

    /// The bootstrap window's instance.
    pub fn is_main(&self) -> bool {
        self.label == MAIN_LABEL
    }

    /// Reads back the `label#nonce` string the contract carries; `None` for anything `Display` never writes.
    pub fn parse(key: &str) -> Option<WindowKey> {
        let (label, nonce) = key.rsplit_once('#')?;
        let parsed = WindowKey { label: label.to_owned(), nonce: nonce.parse().ok()? };
        // Round-tripping rejects what `u64::from_str` alone lets through (`+5`, `05`), so one window has one string.
        (!label.is_empty() && parsed.nonce > 0 && parsed.to_string() == key).then_some(parsed)
    }
}

/// `label#nonce`: the key Rune's `open_window` and the views use.
impl fmt::Display for WindowKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}", self.label, self.nonce)
    }
}

/// Hands out window keys for the whole app. Nonces only grow, so no two instances share one, open or closed.
#[derive(Debug, Default)]
pub struct WindowKeys {
    issued: u64,
    open: BTreeSet<WindowKey>,
}

impl WindowKeys {
    pub fn new() -> WindowKeys {
        WindowKeys::default()
    }

    /// A key for a window about to open. Nonces start at 1.
    pub fn open(&mut self, label: &str) -> WindowKey {
        self.issued += 1;
        let key = WindowKey { label: label.to_owned(), nonce: self.issued };
        self.open.insert(key.clone());
        key
    }

    /// Marks `key`'s window closed; false when it was not open.
    pub fn close(&mut self, key: &WindowKey) -> bool {
        self.open.remove(key)
    }

    /// The open windows, oldest first.
    pub fn open_keys(&self) -> impl Iterator<Item = &WindowKey> {
        let mut keys: Vec<&WindowKey> = self.open.iter().collect();
        keys.sort_by_key(|k| k.nonce);
        keys.into_iter()
    }
}

/// Why a window stays open: the busy sessions it hosts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockReason {
    pub running: Vec<SessionId>,
    pub awaiting_input: Vec<SessionId>,
}

impl BlockReason {
    /// What the window is waiting for, as the user reads it (`1 session running, 2 sessions waiting for you`).
    pub fn summary(&self) -> String {
        let part = |n: usize, what: &str| match n {
            0 => None,
            1 => Some(format!("1 session {what}")),
            n => Some(format!("{n} sessions {what}")),
        };
        let parts: Vec<String> =
            [part(self.running.len(), "running"), part(self.awaiting_input.len(), "waiting for you")].into_iter().flatten().collect();
        parts.join(", ")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloseDecision {
    Allow,
    Block(BlockReason),
}

/// Whether a window hosting `sessions` may close: never while one of them is running or waits for an answer.
pub fn close_decision<'a>(sessions: impl IntoIterator<Item = (&'a SessionId, SessionState)>) -> CloseDecision {
    let mut reason = BlockReason { running: Vec::new(), awaiting_input: Vec::new() };
    for (id, state) in sessions {
        match state {
            SessionState::Idle => {}
            SessionState::Running | SessionState::Background => reason.running.push(id.clone()),
            SessionState::AwaitingInput => reason.awaiting_input.push(id.clone()),
        }
    }
    if reason.running.is_empty() && reason.awaiting_input.is_empty() { CloseDecision::Allow } else { CloseDecision::Block(reason) }
}

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeepLinkTarget {
    Session,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowMenuSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub menu: &'static str,
    pub shortcut: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowCapabilities {
    pub slug: &'static str,
    pub title: &'static str,
    pub default_size: (u32, u32),
    pub min_size: (u32, u32),
    pub hosts_sessions: bool,
    pub deep_link_target: Option<DeepLinkTarget>,
    pub quit_guard_priority: u8,
    pub menu_item: Option<WindowMenuSpec>,
    pub dock_reopen_default: bool,
    pub keeps_app_alive: bool,
    pub native_tabbing: bool,
}

pub const SESSION_CAPS: WindowCapabilities = WindowCapabilities {
    slug: "session",
    title: "Claude Code Manager",
    default_size: (1280, 800),
    min_size: (640, 420),
    hosts_sessions: true,
    native_tabbing: true,
    deep_link_target: Some(DeepLinkTarget::Session),
    quit_guard_priority: 100,
    menu_item: Some(WindowMenuSpec { id: "new-window", label: "New Session Window", menu: "File", shortcut: "cmd+n" }),
    dock_reopen_default: true,
    keeps_app_alive: true,
};

pub const TODOS_CAPS: WindowCapabilities = WindowCapabilities {
    slug: "todos",
    title: "Todos — All",
    default_size: (1040, 720),
    min_size: (640, 420),
    hosts_sessions: false,
    native_tabbing: false,
    deep_link_target: None,
    quit_guard_priority: 50,
    menu_item: Some(WindowMenuSpec { id: "new-todos-window", label: "New Todos Window", menu: "File", shortcut: "cmd+t" }),
    dock_reopen_default: false,
    keeps_app_alive: true,
};

#[cfg(debug_assertions)]
const INSPECTOR_CAPS: WindowCapabilities = WindowCapabilities {
    slug: "inspector",
    title: "Inspector",
    default_size: (1040, 720),
    min_size: (560, 420),
    hosts_sessions: false,
    native_tabbing: false,
    deep_link_target: None,
    quit_guard_priority: 10,
    menu_item: None,
    dock_reopen_default: false,
    keeps_app_alive: true,
};

#[cfg(debug_assertions)]
const COUNTER_CAPS: WindowCapabilities = WindowCapabilities { slug: "counter", title: "Counter", quit_guard_priority: 5, ..INSPECTOR_CAPS };

macro_rules! window_kinds {
    ($($(#[$attr:meta])* $kind:ident => $caps:ident),+ $(,)?)=>{
        #[derive(Clone,Copy,Debug,PartialEq,Eq,Hash,Ord,PartialOrd,serde::Serialize,serde::Deserialize)]
        #[serde(rename_all="snake_case")]
        pub enum WindowKind { $($(#[$attr])* $kind),+ }
        impl WindowKind {
            pub const ALL:&'static [Self]=&[$($(#[$attr])* Self::$kind),+];
            pub const fn capabilities(self)->&'static WindowCapabilities {
                match self {$($(#[$attr])* Self::$kind=>&$caps),+}
            }
        }
    }
}

window_kinds! {
    Session => SESSION_CAPS,
    Todos => TODOS_CAPS,
    #[cfg(debug_assertions)]
    Inspector => INSPECTOR_CAPS,
    #[cfg(debug_assertions)]
    Counter => COUNTER_CAPS,
}

impl Default for WindowKind {
    fn default() -> Self {
        Self::dock_reopen_kind()
    }
}

impl WindowKind {
    pub fn dock_reopen_kind() -> Self {
        Self::ALL.iter().copied().find(|kind| kind.capabilities().dock_reopen_default).unwrap_or(Self::Session)
    }

    pub fn for_deep_link(link: &crate::DeepLink) -> Option<Self> {
        let target = match link {
            crate::DeepLink::Session(_) => DeepLinkTarget::Session,
        };
        Self::ALL.iter().copied().find(|k| k.capabilities().deep_link_target == Some(target))
    }

    pub fn guard_rank(self, focus_seq: u64) -> (u8, u64) {
        (self.capabilities().quit_guard_priority, focus_seq)
    }
}

/// The native placement and controller codec belong to the window host.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RelaunchWindow<P, S> {
    pub kind: WindowKind,
    pub placement: Option<P>,
    pub space: Option<u64>,
    pub state: S,
}
