//! The unified chat contract for both CLIs: what the composer and cards send a session's host, and the events a host
//! reports. Claude (`claude -p` stream-json) and Agy (`agy acp`) differ only in which events they can produce.

use serde::{Deserialize, Serialize};

use super::request::{RequestAnswer, RequestCard};
use crate::session::{Provider, SessionId};

/// A prompt's id: a UUID the client mints. Claude writes it as the prompt line's `uuid` in the session file, so a live
/// prompt and its settled line match; Agy prompts keep it client-side only.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PromptId(pub String);

/// A base64 image: one pasted into the composer and sent with a prompt, or one a transcript's prompt or tool result holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageAttachment {
    pub media_type: String,
    pub base64: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ChatCommand {
    /// Send a prompt: starts the host when none runs, queues (Claude) or steers (Agy >= 1.5.0) mid-turn.
    Send {
        prompt: PromptId,
        text: String,
        images: Vec<ImageAttachment>,
    },
    /// Stop the running turn so the waiting prompts run now (Claude `send_now`); `prompt` arms one not yet queued.
    SendNow {
        prompt: Option<PromptId>,
    },
    /// Take back a prompt still waiting; its text returns to the composer (`ChatEvent::Returned`).
    Withdraw {
        prompt: PromptId,
    },
    /// Stop the running turn (Stop, Esc, `⌘.`, `⌃C`). Drafts and waiting prompts are kept.
    Stop,
    /// Answer (or dismiss) the open question or permission card.
    Answer {
        request: String,
        answer: RequestAnswer,
    },
    SetModel {
        model: Option<String>,
    },
    SetEffort {
        effort: Option<String>,
    },
    /// Agy's session mode (`default`, `auto`, `plan`, …); Claude's permission mode.
    SetMode {
        mode: String,
    },
    /// End the host. Refused while the session awaits the user (`ChatEvent::CloseRefused`) unless `force`.
    Close {
        force: bool,
    },
    /// The snapshot a window opening this session mid-turn replays (`ChatEvent::Snapshot`), then live events above it.
    Snapshot,
    /// Prompts kept on disk when an earlier run ended with them unread; answered by `ChatEvent::Returned`.
    TakeReturned,
}

/// Every event of one host, numbered: a window drops any event at or below the `seq` its snapshot covered.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChatEnvelope {
    pub session: SessionId,
    /// The host's generation, new for every spawn of a CLI on this session.
    pub host: u64,
    /// From 1 per host.
    pub seq: u64,
    pub event: ChatEvent,
}

/// Where a host is in its life.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostPhase {
    /// No CLI runs for this session.
    #[default]
    None,
    /// Spawned, nothing heard yet (Claude before `initialize`'s answer, Agy before `session/new|resume`'s).
    Starting,
    Live,
    /// Being torn down by the client; a send waits for the release.
    Closing,
    Exited,
}

/// What the live turn is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    #[default]
    Idle,
    Running,
    /// Parked on a question or permission card.
    RequiresAction,
}

/// A prompt's progress through the CLI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromptStage {
    /// Written to the CLI, not yet taken.
    Sending,
    /// Waiting behind the running turn (Claude's queue).
    Queued,
    /// Taken into the running turn by an Agy steer.
    Steered,
    Started,
    Completed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Text,
    Thinking,
    ToolUse,
}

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
}

impl TurnFailure {
    /// The kind for an exhausted model quota: agy's `refusal` stop reason, or `QUOTA_EXHAUSTED` in its error step.
    pub const QUOTA_EXHAUSTED: &'static str = "quota_exhausted";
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
}

/// What the activity row shows.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    /// `requesting`, `thinking`, `responding`, `tool:<name>`, `compacting`, `retrying`, `background` (Agy detached work).
    pub label: Option<String>,
    /// When the shown activity started, epoch ms, for the clock.
    pub since_ms: Option<i64>,
    /// `attempt/max` while an API retry waits.
    pub retry: Option<(u32, u32)>,
    pub tokens: Option<u64>,
}

/// What the CLI said about itself at start: models, commands, account.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatInfo {
    pub provider: Provider,
    pub version: Option<String>,
    pub models: Vec<ModelChoice>,
    /// Slash commands, without the slash.
    pub commands: Vec<SlashCommand>,
    pub modes: Vec<String>,
    pub account: Option<String>,
    /// The id the CLI gave the session, when it names one: agy's `session/new` mints its own, so a fresh Agy host
    /// started under a client-minted id is rekeyed to this one.
    #[serde(default)]
    pub session: Option<SessionId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelChoice {
    pub id: String,
    pub label: String,
    pub efforts: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
    pub argument_hint: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatEvent {
    Phase {
        phase: HostPhase,
    },
    Run {
        run: RunState,
    },
    Prompt {
        prompt: PromptId,
        stage: PromptStage,
    },
    /// A message of the live turn started; `prompts` are the prompts it answers (Claude `user_message_uuids`).
    StreamStart {
        message_id: String,
        model: Option<String>,
        prompts: Vec<PromptId>,
    },
    BlockStart {
        message_id: String,
        index: u32,
        block: BlockKind,
        tool_name: Option<String>,
        tool_id: Option<String>,
    },
    Delta {
        message_id: String,
        index: u32,
        text: String,
    },
    BlockStop {
        message_id: String,
        index: u32,
    },
    /// The session file's line for a prompt whose id the file never holds (Agy's user step, `agy_step_uuid`), so the live
    /// prompt is retired once the transcript shows `uuid`.
    PromptSettled {
        prompt: PromptId,
        uuid: String,
    },
    /// A finished block's settled identity: the session file's line `uuid` (Claude) or step uuid (Agy), so the live
    /// block is retired once the transcript holds it.
    Settled {
        message_id: String,
        index: u32,
        uuid: String,
    },
    /// A tool call finished (its result is in the file).
    ToolDone {
        tool_id: String,
        is_error: bool,
    },
    Request {
        card: RequestCard,
    },
    /// The CLI withdrew a card (an interrupt over it, a cancel).
    RequestCancelled {
        request: String,
    },
    /// An answer reached the CLI (`ok`) or failed (`error`); the card leaves only on `ok`.
    RequestSettled {
        request: String,
        ok: bool,
        error: Option<String>,
    },
    /// A local slash command's printed output.
    CommandOutput {
        uuid: Option<String>,
        text: String,
    },
    /// The turn ended. `interrupted` is a Stop, never an error; `local` is a slash command with no model turn.
    TurnEnded {
        ok: bool,
        interrupted: bool,
        local: bool,
        text: Option<String>,
    },
    Failure {
        failure: TurnFailure,
    },
    Exit {
        exit: HostExit,
    },
    Activity {
        activity: Activity,
    },
    Info {
        info: ChatInfo,
    },
    /// The model, effort and mode that answer next.
    Settings {
        model: Option<String>,
        effort: Option<String>,
        mode: Option<String>,
    },
    /// Agy work that outlived its prompt (background command, subagent) is running (`true`) or ended on `usage_update`.
    Detached {
        active: bool,
    },
    /// Prompts that never ran, oldest first: they go back into the composer, ahead of its draft.
    Returned {
        texts: Vec<String>,
    },
    /// `Close` without `force` on a session that awaits the user, or a busy session.
    CloseRefused {
        reason: String,
    },
    /// A command the host could not take (`Send` while closing, an unknown request); `what` names it.
    Refused {
        what: String,
        reason: String,
    },
    /// Replays what a newly attached window needs; live events with a higher `seq` follow.
    Snapshot {
        snapshot: Box<ChatSnapshot>,
    },
}

/// One row of Agy's `conversations/<id>.db` `steps` table, as the hosts layer reads it: user steps name prompts,
/// answering steps settle blocks, and a turn's last rows say whether it really failed (agy reports upstream API errors
/// as `stopReason: "end_turn"`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgyStep {
    pub idx: i64,
    /// 14 user input, 15 planner response, 17 error message, 23 checkpoint, 132 tool result, …
    pub step_type: i64,
    /// 3 done, 6 canceled, 7 error; anything else is still running.
    pub status: i64,
    /// The error text: `step_payload` 24.3.2 for a type-17 row, `error_details` 2 for an errored planner row.
    pub error: Option<String>,
}

/// The step types and status ccm reads (agy's `CORTEX_STEP_TYPE_*`; claude-code-manager-core names no constants).
impl AgyStep {
    pub const USER_INPUT: i64 = 14;
    pub const PLANNER_RESPONSE: i64 = 15;
    /// An upstream error, its text in `step_payload` 24.3.2.
    pub const ERROR_MESSAGE: i64 = 17;
    pub const CHECKPOINT: i64 = 23;
    /// A system notice, such as a finished background task's, rendered as its own turn.
    pub const SYSTEM_MESSAGE: i64 = 101;
    pub const STATUS_ERROR: i64 = 7;
}

/// A host's state for a window that attaches mid-turn.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ChatSnapshot {
    pub phase: HostPhase,
    pub run: RunState,
    pub prompts: Vec<(PromptId, String, PromptStage)>,
    pub requests: Vec<RequestCard>,
    /// The live turn's events so far, in order.
    pub stream: Vec<ChatEvent>,
    pub activity: Activity,
    pub failure: Option<TurnFailure>,
    pub settings: (Option<String>, Option<String>, Option<String>),
    pub info: Option<ChatInfo>,
}
