//! Where a session came from, as its lines record it: a `forkedFrom` stamp on each copied message, one
//! `derived-from` line naming the sessions it was made from, or the author each copied reply names.

use serde::Deserialize;

use crate::session::event::{lenient, Event};

/// Fork provenance recorded on a copied message line. Claude Code's `/branch` and
/// `--fork-session` write this; claude-code-manager's `commit` writes it too.
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct ForkedFrom {
    #[serde(rename = "sessionId")]
    pub session_id: String,
    #[serde(default, rename = "messageUuid")]
    pub message_uuid: Option<String>,
}

/// The sessions this one was made from, oldest first: a `--fork-session` fork of a fork names its grandparent, then
/// its parent. Claude Code writes it once, before the messages it copied, which keep their uuids and carry no
/// `forkedFrom`.
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct DerivedFromEvent {
    #[serde(default, deserialize_with = "lenient")]
    pub sessions: Option<Vec<DerivedSession>>,
}

#[derive(Debug, Clone, serde::Serialize, Deserialize)]
pub struct DerivedSession {
    pub id: String,
    #[serde(default)]
    pub via: Option<String>,
}

impl Event {
    /// The source session id this line was forked from, if any.
    pub fn forked_from_session(&self) -> Option<&str> {
        match self {
            Event::User(e) => e.forked_from.as_ref().map(|f| f.session_id.as_str()),
            Event::Assistant(e) => e.forked_from.as_ref().map(|f| f.session_id.as_str()),
            Event::System(e) => e.forked_from.as_ref().map(|f| f.session_id.as_str()),
            _ => None,
        }
    }

    /// The source MESSAGE uuid this line was forked at (`forkedFrom.messageUuid`),
    /// if any. This is the branch point in the source session.
    pub fn forked_from_message(&self) -> Option<&str> {
        match self {
            Event::User(e) => e.forked_from.as_ref().and_then(|f| f.message_uuid.as_deref()),
            Event::Assistant(e) => e.forked_from.as_ref().and_then(|f| f.message_uuid.as_deref()),
            Event::System(e) => e.forked_from.as_ref().and_then(|f| f.message_uuid.as_deref()),
            _ => None,
        }
    }

    /// The session that first wrote a reply a fork copied (`requestSessionId`).
    pub fn copied_reply_author(&self) -> Option<&str> {
        match self {
            Event::Assistant(e) => e.request_session_id.as_deref(),
            _ => None,
        }
    }

    /// The session a `derived-from` line names as this one's direct parent: its last source, when that one forked it.
    pub fn derived_fork_parent(&self) -> Option<&str> {
        let Event::DerivedFrom(d) = self else { return None };
        let last = d.sessions.as_ref()?.last()?;
        (last.via.as_deref() == Some("fork")).then_some(last.id.as_str())
    }
}
