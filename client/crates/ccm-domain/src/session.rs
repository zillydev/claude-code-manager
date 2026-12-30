//! Sessions as the views see them: a validated id, what the session is doing, and one list row.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A worker's own id, used as the parent when it spawns a session.
pub const SESSION_ENV: &str = "CCM_SESSION_ID";

/// The session that spawned this worker, when it has a parent.
pub const PARENT_ENV: &str = "CCM_PARENT_SESSION_ID";

/// The longest id accepted: most ids are 36-character UUIDs and OpenCode's `ses_…` 30 characters, so this is generous.
pub const MAX_ID_LEN: usize = 128;

/// A session's id: 1 to `MAX_ID_LEN` ASCII letters, digits, `-` or `_`. The id reaches window keys,
/// element keys and deep links, so nothing that could split a path (`/`, `?`, `#`, `:`) gets in.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SessionId(String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidSessionId(pub String);

impl fmt::Display for InvalidSessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not a session id: {:?} (1-{MAX_ID_LEN} ASCII letters, digits, '-' or '_')", self.0)
    }
}

impl std::error::Error for InvalidSessionId {}

impl TryFrom<String> for SessionId {
    type Error = InvalidSessionId;
    fn try_from(raw: String) -> Result<SessionId, InvalidSessionId> {
        SessionId::new(raw)
    }
}

impl From<SessionId> for String {
    fn from(id: SessionId) -> String {
        id.0
    }
}

impl SessionId {
    pub fn new(raw: impl Into<String>) -> Result<SessionId, InvalidSessionId> {
        let raw = raw.into();
        let valid = !raw.is_empty() && raw.len() <= MAX_ID_LEN && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if valid { Ok(SessionId(raw)) } else { Err(InvalidSessionId(raw)) }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What names a session whose title is unknown: its id's first 8 characters, after the `ses_` every OpenCode id
    /// opens with.
    pub fn short(&self) -> &str {
        let shared = if self.0.starts_with("ses_") { 4 } else { 0 };
        self.0.get(..shared + 8).unwrap_or(&self.0)
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Which CLI owns a session: Claude Code (`claude -p` over stream-json), Antigravity CLI (`agy acp`), Codex CLI
/// (`codex app-server`) or OpenCode (its own background service's HTTP API).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Claude,
    Agy,
    Codex,
    OpenCode,
}

impl Provider {
    /// Every provider, in the order lists show them.
    pub const ALL: [Provider; 4] = [Provider::Claude, Provider::Agy, Provider::Codex, Provider::OpenCode];

    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Agy => "agy",
            Provider::Codex => "codex",
            Provider::OpenCode => "opencode",
        }
    }

    /// The provider whose word `name` is.
    pub fn parse(name: &str) -> Option<Provider> {
        Provider::ALL.into_iter().find(|p| p.as_str() == name)
    }

    /// Whether the CLI forks and deletes its own sessions (Codex's `thread/fork` and `thread/archive`, OpenCode's service)
    /// rather than this client copying or removing their files; such a fork cuts only where a turn names its fork point.
    pub fn forks_natively(self) -> bool {
        matches!(self, Provider::Codex | Provider::OpenCode)
    }

    /// Whether a fork keeps the turns before its fork point in its parent's file, read from there, rather than copying
    /// them into its own (OpenCode's): Codex's `history_base`.
    pub fn forks_read_parent(self) -> bool {
        self == Provider::Codex
    }

    /// Whether the session itself says what it runs on, also after another client switched it (OpenCode's service), so a
    /// start names only what the user picked since.
    pub fn keeps_settings(self) -> bool {
        self == Provider::OpenCode
    }

    /// Who the chat's copy names: "Claude", "Antigravity", "Codex" or "OpenCode".
    pub fn who(self) -> &'static str {
        match self {
            Provider::Claude => "Claude",
            Provider::Agy => "Antigravity",
            Provider::Codex => "Codex",
            Provider::OpenCode => "OpenCode",
        }
    }
}

/// What a session is doing: its live host's state, or, with no host in this app, `Running` while its file's unfinished
/// turn is fresh or an outside process holding it says it works (core's status verdict), else `Idle`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    #[default]
    Idle,
    /// A turn is streaming.
    Running,
    /// Background tasks or detached work run on with no active foreground turn.
    Background,
    /// A question or permission card waits for the user.
    AwaitingInput,
}

impl SessionState {
    /// Whether closing the window that hosts it would lose work or a pending answer.
    pub fn is_busy(self) -> bool {
        !matches!(self, SessionState::Idle)
    }

    pub fn label(self) -> &'static str {
        match self {
            SessionState::Idle => "idle",
            SessionState::Running => "running",
            SessionState::Background => "background",
            SessionState::AwaitingInput => "waiting for you",
        }
    }
}

/// One session in a list, as discovery finds it on disk plus what it is doing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRow {
    pub id: SessionId,
    /// The machine whose daemon listed it; `MultiBackend` stamps remote rows.
    #[serde(default)]
    pub machine: crate::MachineId,
    /// What the CLI calls it: its rename, else its generated title, else its latest typed prompt (`naming`).
    /// The user's alias lives in session meta and wins over this in views.
    pub title: String,
    /// The CLI generated `title`: it is no prompt, nor a rename the CLI's files tell apart.
    #[serde(default)]
    pub has_generated_title: bool,
    /// The project's short label (the last part of its working directory).
    pub project: String,
    pub state: SessionState,
    pub provider: Provider,
    pub cwd: Option<String>,
    /// The branch the session last worked on (Claude's newest `gitBranch`, Agy's workspace); never a detached `HEAD`.
    pub git_branch: Option<String>,
    /// The session's file (a Claude or Codex `.jsonl`, an Agy `conversations/<id>.db`), or OpenCode's `<database>/<id>`.
    pub file_path: String,
    /// The file's modification time, epoch milliseconds.
    pub mtime_ms: i64,
    /// The last real conversation turn, epoch milliseconds; never a rename's mtime.
    pub last_event_ms: Option<i64>,
    pub latest_prompt: Option<String>,
    /// The file's last turn hands the turn to the user (a finished reply or a parked question).
    pub awaiting_input: bool,
    /// The questions its CLI asked without waiting, by call id, that no prompt has followed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_asks: Vec<String>,
    /// The current context size in tokens.
    pub total_tokens: u64,
    /// The model the last reply ran on, as its CLI names it, and that reply's reasoning effort; or what a session that
    /// keeps its settings itself (`Provider::keeps_settings`) was switched to since.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    /// The direct supervisor of a spawned worker, independent of fork and copy lineage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawned_by: Option<SessionId>,
    /// The automation whose workspace it works in or whose run started it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation: Option<crate::backend::automations::SessionAutomation>,
    pub lineage: LineageRefs,
}

/// Where a session came from: an explicit fork, or a copy inferred from shared message uuids.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineageRefs {
    pub forked_from: Option<SessionId>,
    /// The parent's message uuid the fork was cut at.
    pub forked_from_message: Option<String>,
    pub copied_from: Option<SessionId>,
    pub copied_from_message: Option<String>,
    /// How many messages the copy shares with `copied_from`.
    pub copied_overlap: Option<u32>,
    /// This file's uuid for the last message copied from the parent: every later message was written in the fork.
    pub fork_boundary: Option<String>,
    /// What to call this fork under its parent.
    pub fork_label: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_take_uuids_and_refuse_path_characters() {
        assert!(SessionId::new("0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10").is_ok());
        assert!(SessionId::new("agy_1").is_ok());
        assert!(SessionId::new("ses_d43e4c2d8ffe7y0FRdesX63X7G").is_ok());
        for bad in ["", "a/b", "a?b", "a#b", "a:b", "é", " a"] {
            assert_eq!(SessionId::new(bad), Err(InvalidSessionId(bad.to_owned())), "{bad:?}");
        }
        assert!(SessionId::new("a".repeat(MAX_ID_LEN)).is_ok());
        assert!(SessionId::new("a".repeat(MAX_ID_LEN + 1)).is_err());
    }

    #[test]
    fn a_short_id_keeps_8_characters_after_the_prefix_every_opencode_id_has() {
        for (id, want) in [
            ("0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10", "0b7c3c2e"),
            ("ses_0d43eb1c2ffeAbCd", "ses_0d43eb1c"),
            ("ses_0d4", "ses_0d4"),
            ("a", "a"),
        ] {
            assert_eq!(SessionId::new(id).unwrap().short(), want);
        }
    }

    #[test]
    fn a_provider_travels_under_its_own_word() {
        for provider in Provider::ALL {
            assert_eq!(serde_json::to_value(provider).unwrap(), provider.as_str());
            assert_eq!(Provider::parse(provider.as_str()), Some(provider));
        }
        assert_eq!(Provider::ALL.map(Provider::as_str), ["claude", "agy", "codex", "opencode"]);
        assert_eq!(Provider::parse("gemini"), None);
        assert!(Provider::OpenCode.forks_natively() && !Provider::OpenCode.forks_read_parent(), "a fork copies its rows");
    }

    #[test]
    fn a_row_from_an_older_daemon_claims_no_generated_title() {
        let row = crate::appearance::testkit::row("s1", LineageRefs::default());
        let mut json = serde_json::to_value(SessionRow { has_generated_title: true, ..row }).unwrap_or_else(|e| panic!("{e}"));
        let read = |json: &serde_json::Value| serde_json::from_value::<SessionRow>(json.clone()).unwrap_or_else(|e| panic!("{e}"));
        assert!(read(&json).has_generated_title);
        json.as_object_mut().unwrap_or_else(|| panic!("a row is an object")).remove("has_generated_title");
        assert!(!read(&json).has_generated_title);
    }

    #[test]
    fn only_idle_is_not_busy() {
        assert!(!SessionState::Idle.is_busy());
        assert!(SessionState::Running.is_busy());
        assert!(SessionState::Background.is_busy());
        assert!(SessionState::AwaitingInput.is_busy());
    }
}
