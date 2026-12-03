//! A rendered session as the transcript view reads it: settled turns from the session file (Claude `.jsonl`, Agy
//! `conversations/<id>.db` + export), in file order. `machines::host::reconcile` joins the live stream onto these.

use serde::{Deserialize, Serialize};

use super::chat::ImageAttachment;
use crate::session::{Provider, SessionId};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub session: SessionId,
    pub provider: Provider,
    pub title: String,
    pub latest_prompt: Option<String>,
    pub turns: Vec<Turn>,
    /// Read-only: a rewound branch, not the file's tip.
    pub branch: Option<String>,
    pub stats: TurnStats,
}

/// What the live tail found since the last delta. `turns` replaces the transcript's turns from `from` on (the last
/// turn may have grown); `results` settle tool calls already shown.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TranscriptDelta {
    pub from: u32,
    pub turns: Vec<Turn>,
    pub results: Vec<ToolResult>,
    pub title: Option<String>,
    pub latest_prompt: Option<String>,
    pub stats: Option<TurnStats>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnStats {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub context_tokens: u64,
    pub messages: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    /// The head line's uuid: the turn's identity, what bookmarks and marks store.
    pub uuid: String,
    /// Every file line uuid the turn covers (a merged assistant reply has several).
    pub uuids: Vec<String>,
    /// The uuid its sender gave a prompt queued mid-turn (`queued_command`'s `source_uuid`).
    pub sent_as: Option<String>,
    /// The earlier prompts Claude merged into this one line (`mergedSendUuids`).
    pub merged_uuids: Vec<String>,
    /// Each line's API message id, in order: a message's n-th line is its n-th block.
    pub message_ids: Vec<String>,
    /// The line a fork cut here copies up to.
    pub fork_uuid: Option<String>,
    pub at_ms: Option<i64>,
    pub kind: TurnKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TurnKind {
    User {
        text: String,
        /// Pasted or attached images, in content order.
        images: Vec<ImageAttachment>,
    },
    Assistant {
        model: Option<String>,
        effort: Option<String>,
        blocks: Vec<Block>,
    },
    /// A slash command and what it printed.
    Command {
        command: String,
        output: Option<String>,
    },
    /// A `!` shell command typed in the TUI.
    Bash {
        command: String,
        output: Option<String>,
    },
    System {
        text: String,
    },
    TaskNotification {
        text: String,
    },
    /// A message another Claude session sent this one.
    PeerMessage {
        kind: PeerKind,
        /// The teammate's name, the subagent's agent id, or the other session's name.
        from: String,
        /// A teammate's team colour (`blue`, `green`, …).
        color: Option<String>,
        /// What a structured notice is (`idle`, `shutdown request`); `None` for a plain message.
        tag: Option<String>,
        text: String,
    },
    ApiError {
        text: String,
    },
    Interrupted,
    /// Everything above was compacted; `summary` is the summary Claude kept.
    Compaction {
        messages_before: u32,
        summary: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Block {
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    /// Claude's summarized-thinking line.
    Narration {
        text: String,
    },
    ToolCall {
        id: String,
        name: String,
        input_json: String,
        summary: String,
        result: Option<ToolResult>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolResult {
    pub tool_id: String,
    pub text: String,
    pub is_error: bool,
    /// Images the tool returned (a browser screenshot).
    pub images: Vec<ImageAttachment>,
    /// The files a shell command changed (Claude Code's `bashEditDiff`).
    pub file_changes: Option<FileChanges>,
}

impl ToolResult {
    /// A result that is only text.
    pub fn text(tool_id: impl Into<String>, text: impl Into<String>, is_error: bool) -> ToolResult {
        ToolResult { tool_id: tool_id.into(), text: text.into(), is_error, images: Vec::new(), file_changes: None }
    }
}

/// Who sent a peer message: an agent-team teammate, a subagent of this session, or another local session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PeerKind {
    Teammate,
    Subagent,
    Session,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChanges {
    pub files: Vec<FileChange>,
    /// Changed files Claude Code left out of `files`.
    pub more: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    /// The command created the file rather than changing it.
    pub created: bool,
    pub hunks: Vec<Hunk>,
}

/// One unified-diff hunk; each line keeps its ` `, `+` or `-` prefix.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub old_start: u64,
    pub old_lines: u64,
    pub new_start: u64,
    pub new_lines: u64,
    pub lines: Vec<String>,
}
