//! A rendered session as the transcript view reads it: settled turns from the session file (Claude `.jsonl`, Agy
//! `conversations/<id>.db` + export), in file order. `machines::host::reconcile` joins the live stream onto these.

use serde::{Deserialize, Serialize};

use super::chat::ImageAttachment;
use crate::session::{Provider, SessionId};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    #[serde(default)]
    pub machine: crate::MachineId,
    pub session: SessionId,
    /// `None` for a session `NewSession` minted that has no provider yet.
    #[serde(default)]
    pub provider: Option<Provider>,
    pub title: String,
    pub latest_prompt: Option<String>,
    pub turns: Vec<Turn>,
    /// Read-only: a rewound branch, not the file's tip.
    pub branch: Option<String>,
    pub stats: TurnStats,
}

/// What the live tail found since the last delta. `turns` replaces the transcript's turns from `from` on (the last
/// turn may have grown); `results` settle tool calls already shown. `title` and `latest_prompt` are the heading and
/// change together: a delta with a title carries the latest prompt as it now stands.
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
    /// Every input token the API processed, cache reads and writes included.
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub context_tokens: u64,
    pub messages: u32,
    #[serde(default)]
    pub cache_write_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    /// From the first line's time to the last's.
    #[serde(default)]
    pub duration_secs: Option<u64>,
    /// Most used first.
    #[serde(default)]
    pub models: Vec<ModelUsage>,
    /// The CLI's version, where the session's file names one for the whole session (Codex's).
    #[serde(default)]
    pub cli_version: Option<String>,
}

/// How many reply lines one model wrote, and at which reasoning efforts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelUsage {
    pub model: String,
    pub lines: u32,
    /// Most used first; lines that recorded no effort are left out.
    pub efforts: Vec<EffortUsage>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffortUsage {
    pub effort: String,
    pub lines: u32,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fast: Option<bool>,
        blocks: Vec<Block>,
        /// The context window its last request that reported usage filled.
        #[serde(default)]
        context_tokens: Option<u64>,
        /// Each block's timestamp (epoch ms), parallel to `blocks`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        block_times: Vec<Option<i64>>,
    },
    /// A slash command and what it printed.
    Command {
        command: String,
        output: Option<String>,
    },
    /// A `!` shell command typed in the TUI; `output` is its stdout.
    Bash {
        command: String,
        output: Option<String>,
        #[serde(default)]
        stderr: Option<String>,
    },
    System {
        text: String,
    },
    /// A background task's end: `summary` heads it, `status` chips it (`completed`, `failed`, `stopped`) and `text` is
    /// the task's result.
    TaskNotification {
        text: String,
        #[serde(default)]
        status: Option<String>,
        #[serde(default)]
        summary: Option<String>,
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
    /// `summarized`: a `∴` summary of the reasoning (Claude 2.1.326+, every Agy thought), which `Mode::narration`
    /// governs. Otherwise real thinking, which Claude persists empty and nothing draws.
    Thinking {
        text: String,
        #[serde(default)]
        summarized: bool,
    },
    /// Claude's `· summary` line: a thinking block carrying a short summary of the reasoning.
    Narration {
        text: String,
    },
    ToolCall {
        id: String,
        name: String,
        input_json: String,
        summary: String,
        result: Option<ToolResult>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context_tokens: Option<ToolTokens>,
    },
}

/// How many tokens a tool call added to the context window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ToolTokens {
    pub tokens: u64,
    /// `true` when measured unambiguously from the next request's context delta; `false` when split or estimated.
    pub exact: bool,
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

impl Transcript {
    /// A session `NewSession` minted that has no file yet: nothing to show.
    pub fn fresh(session: SessionId, provider: Option<Provider>) -> Transcript {
        Transcript {
            machine: Default::default(),
            session,
            provider,
            title: String::new(),
            latest_prompt: None,
            turns: Vec::new(),
            branch: None,
            stats: TurnStats::default(),
        }
    }

    /// The delta that brings a view of `fresh` to this render.
    pub fn catch_up(&self) -> TranscriptDelta {
        TranscriptDelta {
            from: 0,
            turns: self.turns.clone(),
            results: Vec::new(),
            title: Some(self.title.clone()),
            latest_prompt: self.latest_prompt.clone(),
            stats: Some(self.stats.clone()),
        }
    }

    /// Folds a delta in as the contract says: turns replace from `from`, results settle their calls, a new heading
    /// replaces title and latest prompt together. Folding the same delta twice changes nothing. Returns the indexes of
    /// the turns whose content changed, as `TranscriptDelta::apply_turns` does.
    pub fn apply(&mut self, delta: TranscriptDelta) -> Vec<usize> {
        let changed = delta.apply_turns(&mut self.turns);
        if let Some(title) = delta.title {
            self.title = title;
            self.latest_prompt = delta.latest_prompt;
        }
        if let Some(stats) = delta.stats {
            self.stats = stats;
        }
        changed
    }
}

impl TranscriptDelta {
    /// The delta's turns and results folded into `turns`: the indexes of turns whose content changed, ascending. Turns
    /// starting past the end would leave a gap (no tail sends that), so only the results of such a delta land.
    pub fn apply_turns(&self, turns: &mut Vec<Turn>) -> Vec<usize> {
        let from = usize::try_from(self.from).unwrap_or(usize::MAX);
        let mut changed = Vec::new();
        if from <= turns.len() {
            turns.truncate(from);
            turns.extend(self.turns.iter().cloned());
            changed.extend(from..turns.len());
        }
        let from = from.min(turns.len());
        // A call settled twice in one delta keeps the last result, as applying them in order would leave it.
        let mut seen = std::collections::HashSet::new();
        let last: Vec<&ToolResult> = self.results.iter().rev().filter(|r| seen.insert(r.tool_id.as_str())).collect();
        for result in last {
            for (at, turn) in turns.iter_mut().enumerate().take(from) {
                if turn.settle(result) && !changed.contains(&at) {
                    changed.push(at);
                }
            }
        }
        changed.sort_unstable();
        changed
    }
}

impl Turn {
    /// Shows `result` under the call it answers, if this turn made that call; true when that changed the turn.
    pub fn settle(&mut self, result: &ToolResult) -> bool {
        let TurnKind::Assistant { blocks, .. } = &mut self.kind else { return false };
        let mut changed = false;
        for b in blocks {
            if let Block::ToolCall { id, result: slot, .. } = b
                && *id == result.tool_id
                && slot.as_ref() != Some(result)
            {
                *slot = Some(result.clone());
                changed = true;
            }
        }
        changed
    }
}

impl Block {
    /// A thinking block as a file holds it: Claude persists real thinking as an empty string, so any text is a summary.
    pub fn thinking(text: impl Into<String>) -> Block {
        let text = text.into();
        let summarized = !text.trim().is_empty();
        Block::Thinking { text, summarized }
    }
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

/// Identifies one local image file referenced by a specific reply block in a session.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TurnImageKey {
    pub session: SessionId,
    pub turn: String,
    pub block: usize,
    pub path: String,
}

/// How a turn's local image relates to the current file on disk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageSource {
    /// Matches the live file on disk (or was just read live).
    #[default]
    Live,
    /// Served from an archived snapshot because the original file is no longer on disk.
    Archived,
    /// Served from an archived snapshot because the file on disk was later modified.
    Snapshot,
}

impl ImageSource {
    pub fn is_archived(self) -> bool {
        !matches!(self, ImageSource::Live)
    }
}

/// A turn-scoped local image's bytes alongside whether it came from an archived snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnImage {
    pub image: ImageAttachment,
    #[serde(default)]
    pub source: ImageSource,
}

#[cfg(test)]
mod tests;
