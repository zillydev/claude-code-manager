//! Global find's answer. The query grammar is `crate::find::query`; in-session find never reaches the backend
//! (`crate::find::matcher` runs over the open transcript).

use serde::{Deserialize, Serialize};

use crate::session::SessionId;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindPage {
    pub query: String,
    pub page: u32,
    pub hits: Vec<FindHit>,
    /// More hits exist past this page.
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindHit {
    #[serde(default)]
    pub machine: crate::MachineId,
    pub session: SessionId,
    /// The message line the hit is in; the transcript opens at its turn.
    pub message_uuid: String,
    pub role: String,
    pub at_ms: Option<i64>,
    /// The matched text with some context: up to three excerpt windows, adjacent ones merged and the rest joined by
    /// ` … `.
    pub snippet: String,
    /// The byte range of every match the snippet shows, in order.
    pub ranges: Vec<(u32, u32)>,
    /// The query's occurrences across the whole message, which may be more than the snippet shows (0 for a hit of a
    /// query with no text).
    pub match_count: u32,
}
