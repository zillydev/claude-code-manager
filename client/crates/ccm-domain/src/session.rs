//! Sessions as the views see them: a validated id, what the session is doing, and one list row.

use std::fmt;

/// The longest id accepted: Claude Code and Antigravity ids are 36-character UUIDs, so this is generous.
pub const MAX_ID_LEN: usize = 128;

/// A session's id: 1 to `MAX_ID_LEN` ASCII letters, digits, `-` or `_`. The id reaches window keys,
/// element keys and deep links, so nothing that could split a path (`/`, `?`, `#`, `:`) gets in.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidSessionId(pub String);

impl fmt::Display for InvalidSessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not a session id: {:?} (1-{MAX_ID_LEN} ASCII letters, digits, '-' or '_')", self.0)
    }
}

impl std::error::Error for InvalidSessionId {}

impl SessionId {
    pub fn new(raw: impl Into<String>) -> Result<SessionId, InvalidSessionId> {
        let raw = raw.into();
        let valid = !raw.is_empty() && raw.len() <= MAX_ID_LEN && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if valid { Ok(SessionId(raw)) } else { Err(InvalidSessionId(raw)) }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a session's host is doing. A session with no live host is `Idle`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SessionState {
    Idle,
    /// A turn is streaming.
    Running,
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
            SessionState::AwaitingInput => "awaiting input",
        }
    }
}

/// One session in a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRow {
    pub id: SessionId,
    pub title: String,
    /// The project's short label (the last part of its working directory).
    pub project: String,
    pub state: SessionState,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_take_uuids_and_refuse_path_characters() {
        assert!(SessionId::new("0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10").is_ok());
        assert!(SessionId::new("agy_1").is_ok());
        for bad in ["", "a/b", "a?b", "a#b", "a:b", "é", " a"] {
            assert_eq!(SessionId::new(bad), Err(InvalidSessionId(bad.to_owned())), "{bad:?}");
        }
        assert!(SessionId::new("a".repeat(MAX_ID_LEN)).is_ok());
        assert!(SessionId::new("a".repeat(MAX_ID_LEN + 1)).is_err());
    }

    #[test]
    fn only_idle_is_not_busy() {
        assert!(!SessionState::Idle.is_busy());
        assert!(SessionState::Running.is_busy());
        assert!(SessionState::AwaitingInput.is_busy());
    }
}
