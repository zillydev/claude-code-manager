//! What a host knows of its session beyond the stream: how the last turn failed, how the CLI last exited, the activity
//! row, and the snapshot a window attaching mid-turn (or after a crash) replays. Every field added after the first
//! release is serde-defaulted, so an older document still reads.

use serde::{Deserialize, Serialize};

use super::{Applied, BackgroundTask, ChatEvent, ChatInfo, HostPhase, ImageAttachment, PromptId, PromptStage, RunState};
use crate::backend::request::RequestCard;

/// Why a turn failed, as the notice and its Retry read it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnFailure {
    /// `rate_limit`, `server_error`, `authentication_failed`, `quota_exhausted`, `validation_required`, …
    pub kind: String,
    pub status: Option<u16>,
    pub message: String,
    /// When a usage limit resets, epoch seconds.
    pub resets_at: Option<i64>,
    /// A URL the user must visit (Agy `VALIDATION_REQUIRED`).
    pub action_url: Option<String>,
    /// The prompts the failed turn answered.
    pub prompts: Vec<PromptId>,
    /// Those prompts' texts, oldest first: what the notice's Edit puts back in the box.
    #[serde(default)]
    pub texts: Vec<String>,
    /// Why the model stopped (Claude's `stop_reason`, Agy's `stopReason`): `refusal` is a safeguard ending the reply.
    #[serde(default)]
    pub stop_reason: Option<String>,
    /// Which usage limit was hit (Claude's `rateLimitType`: `five_hour`, `seven_day`, `overage`, …).
    #[serde(default)]
    pub limit: Option<String>,
}

impl TurnFailure {
    /// The kind for an exhausted model quota: agy's `refusal` stop reason, or `QUOTA_EXHAUSTED` in its error step.
    pub const QUOTA_EXHAUSTED: &'static str = "quota_exhausted";
    /// The kind for a CLI that ran and refused the session, so no turn began.
    pub const SESSION_START: &'static str = "session_start";
}

/// The host died or never started.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostExit {
    pub code: Option<i32>,
    /// The last lines the CLI wrote on stderr.
    pub stderr_tail: Vec<String>,
    /// The client closed it (Close, window close, quit); not a crash.
    pub closed: bool,
    /// It exited before it was ever live.
    pub at_start: bool,
    /// A turn was running or parked when it went.
    pub during_turn: bool,
    /// Its CLI could not be run at all (a missing binary): a new session's provider is still open to choose.
    #[serde(default)]
    pub spawn_failed: bool,
}

/// What the activity row shows. The driver names the step (`label`, its clock, retry, tokens, Claude's background
/// tasks); the host adds the turn's clock, how the last turn ended, and Agy's detached work.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    /// `requesting`, `thinking`, `responding`, `tool:<name>`, `compacting`, `retrying`, `waiting_tasks` (open RPC), `background` (detached).
    pub label: Option<String>,
    /// When the shown activity started, epoch ms, for the clock.
    pub since_ms: Option<i64>,
    /// `attempt/max` while an API retry waits.
    pub retry: Option<(u32, u32)>,
    pub tokens: Option<u64>,
    /// When the running turn began, epoch ms; none between turns.
    #[serde(default)]
    pub turn_since_ms: Option<i64>,
    /// How the last turn ended, until the next one begins (a local slash command leaves none).
    #[serde(default)]
    pub ended: Option<TurnEnd>,
    /// Why the waiting retry retries: `server`, `rate_limited`, `unreachable` or `other`.
    #[serde(default)]
    pub retry_cause: Option<String>,
    /// When the waiting retry goes out, epoch ms.
    #[serde(default)]
    pub retry_at_ms: Option<i64>,
    /// Tasks still running in the background, which outlive the turn (Claude's background tasks, Agy's detached work).
    #[serde(default)]
    pub background: u32,
    /// What runs in the background, oldest first: the chip and panel's rows.
    #[serde(default)]
    pub background_tasks: Vec<BackgroundTask>,
}

/// How a turn ended and how long it took.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnEnd {
    pub outcome: TurnOutcome,
    pub took_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnOutcome {
    Done,
    /// A Stop (or Send now) cut it.
    Stopped,
    Failed,
}

/// A prompt the host has not answered yet, as a snapshot hands it to a window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldPrompt {
    pub prompt: PromptId,
    pub text: String,
    #[serde(default)]
    pub images: Vec<ImageAttachment>,
    pub stage: PromptStage,
}

/// A host's state for a window that attaches mid-turn, or shows the session after its host ended.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatSnapshot {
    pub phase: HostPhase,
    pub run: RunState,
    pub prompts: Vec<HeldPrompt>,
    pub requests: Vec<RequestCard>,
    /// The live turn's events so far, in order.
    pub stream: Vec<ChatEvent>,
    pub activity: Activity,
    pub failure: Option<TurnFailure>,
    #[serde(default)]
    pub settings: Applied,
    /// The session's own, else what the provider's CLI last said (so `/` and the model menu work before a first send).
    pub info: Option<ChatInfo>,
    /// How the last host ended, until the next turn runs: a reopened window draws the crash or start notice from it.
    #[serde(default)]
    pub exit: Option<HostExit>,
    /// How many prompts that exit handed back to the composer.
    #[serde(default)]
    pub returned: u32,
    /// The waiting prompts ↑ and the queue tray's Withdraw may take back, oldest first.
    #[serde(default)]
    pub withdrawable: Vec<PromptId>,
}
