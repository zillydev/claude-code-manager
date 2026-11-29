//! Chat hosting: a session's `claude` run headless over stream-json, driven from the Manager view
//! instead of a PTY. Design: `docs/notes/chat-pane.md`.

pub mod activity;
pub mod commands;
pub mod control;
pub mod errors;
pub mod host;
pub mod info;
pub mod protocol;
pub mod returned;
pub mod settings;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The Tauri event the owning window hears, with a [`ChatEventEnvelope`] payload.
pub const CHAT_EVENT: &str = "chat-event";

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChatEventEnvelope {
    pub session_id: String,
    /// The host that said it: its pool key, fresh per spawn.
    pub host: String,
    /// Its place among that host's events, from 1, so a window drops what a snapshot already gave it.
    pub seq: u64,
    pub event: ChatEvent,
}

/// The Tauri event the owning window hears when a host's [`info::ChatInfo`] changes, with a [`ChatInfoEnvelope`].
pub const CHAT_INFO_EVENT: &str = "chat-info";

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChatInfoEnvelope {
    pub session_id: String,
    pub info: info::ChatInfo,
}

/// What claude says it is doing (`system/session_state_changed`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Idle,
    Running,
    RequiresAction,
}

/// Where one prompt is in claude's queue (`command_lifecycle`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QueueState {
    Queued,
    Started,
    Completed,
    Cancelled,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BlockKind {
    Text,
    Thinking,
    ToolUse { id: String, name: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: String,
    /// Shown while the option is highlighted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
}

/// One question of an `AskUserQuestion` call, as claude sent it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub question: String,
    #[serde(default)]
    pub header: String,
    pub options: Vec<QuestionOption>,
    #[serde(default)]
    pub multi_select: bool,
}

/// One thing the window hears about a chat-hosted session. Main-thread only: a subagent's own
/// stream and messages are not forwarded.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatEvent {
    State { state: RunState },
    Queue { uuid: String, state: QueueState },
    /// A new API message begins streaming; block indexes that follow are within it.
    StreamStart {
        message_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// The prompts this message answers (`user_message_uuids`): on a prompt's turn's first message only.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        prompts: Vec<String>,
    },
    /// `effort`: what Claude applied when the block started, as its last `get_settings` answer said; the host stamps it.
    BlockStart {
        index: u32,
        block: BlockKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
    },
    TextDelta { index: u32, text: String },
    ThinkingDelta { index: u32, text: String },
    ToolInputDelta { index: u32, partial_json: String },
    BlockStop { index: u32 },
    /// One finished block reached the session file as the line `uuid`: the oldest stopped block of
    /// `message_id` not yet given a uuid.
    Message { uuid: String, message_id: String },
    Question { request_id: String, tool_use_id: String, questions: Vec<Question> },
    /// `reason` is Claude Code's `decision_reason`, without ANSI escapes; `display_name` is carried, not drawn.
    Permission {
        request_id: String,
        tool_use_id: String,
        tool_name: String,
        input: Value,
        reason: Option<String>,
        display_name: Option<String>,
        title: Option<String>,
        description: Option<String>,
        default_to_no: bool,
        requires_user_interaction: bool,
        agent_id: Option<String>,
    },
    /// Claude withdrew a question or permission it had asked for.
    RequestCancelled { request_id: String },
    /// A turn ended. `local` marks a slash command that ran without a model turn, whose output is `text`;
    /// `interrupted`, a turn the user stopped.
    Result { ok: bool, subtype: String, text: Option<String>, local: bool, interrupted: bool },
    /// Claude's synthetic error message (`is_api_error_message`): the turn failed, and why.
    ApiError(errors::TurnFailure),
    /// What a local slash command printed (its `<synthetic>` line, or a replayed `<local-command-stdout>` line); `uuid`
    /// is the session file's line holding it, under its command's line.
    CommandOutput { uuid: String, text: String },
    /// What Claude is doing now, sent whenever it changes.
    Activity { activity: activity::Activity },
    /// The process is gone; `stderr` is its last few lines. `closed`: ccm took it out of the pool before it died (a
    /// close, a take-over, a window or the app closing); otherwise it ended by itself.
    Exit { code: Option<i32>, stderr: String, closed: bool },
}

/// Which kind of process hosts a session's `claude`.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum HostKind {
    Terminal,
    Chat,
}
