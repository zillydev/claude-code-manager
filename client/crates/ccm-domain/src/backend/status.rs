//! `session-status.json`, the file other tools (a status bar, a hook) read to see which sessions run, wait for the user
//! or have unread replies, and which window hosts them (schema v1, snake_case).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::session::Provider;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatusDoc {
    pub version: u32,
    /// Epoch seconds of the write; a change to this alone never rewrites the file.
    pub updated: f64,
    /// Keyed by session id.
    pub sessions: BTreeMap<String, SessionStatus>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Indicator {
    /// A permission or question card waits for the user.
    Waiting,
    /// Finished since the user last looked.
    Unread,
    Running,
    /// Only background tasks or detached work are running.
    Background,
    Idle,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionStatus {
    pub state: Indicator,
    /// True when background tasks or detached work are running in the host (also set alongside `state: "unread"`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub background: bool,
    pub awaiting_input: bool,
    /// Epoch seconds of the last real turn.
    pub last_event_at: i64,
    pub cwd: Option<String>,
    pub title: String,
    /// The OS window number (`NSWindow.windowNumber`) of the window hosting the session's CLI.
    pub window: Option<i64>,
    pub hosted: bool,
    pub provider: Provider,
}
