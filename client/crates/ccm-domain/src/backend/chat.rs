//! The unified chat contract for every CLI: what the composer and cards send a session's host, and the events a host
//! reports. They differ only in which events they can produce.

use serde::{Deserialize, Serialize};

use super::request::{RequestAnswer, RequestCard};
use crate::session::{Provider, SessionId};

mod levels;
mod listed;
mod snapshot;
mod tasks;

pub use levels::{CLAUDE_EFFORTS, EFFORTS, collapse_levels, split_level, split_unlisted};
pub use listed::unlisted;
pub use snapshot::{Activity, ChatSnapshot, HeldPrompt, HostExit, TurnEnd, TurnFailure, TurnOutcome};
pub use tasks::{BackgroundTask, BackgroundTaskKind, BackgroundTaskRelation, STOP_TASK};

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

/// A prompt that never ran, as it goes back to the composer: its text (blank for an image alone) and its images.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReturnedPrompt {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageAttachment>,
}

impl From<String> for ReturnedPrompt {
    fn from(text: String) -> ReturnedPrompt {
        ReturnedPrompt { text, images: Vec::new() }
    }
}

/// The texts of `returned`, in order.
pub fn returned_texts(returned: &[ReturnedPrompt]) -> Vec<String> {
    returned.iter().map(|r| r.text.clone()).collect()
}

/// What a prompt sent while a turn runs does; idle, every mode starts a turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendMode {
    /// Waits until the whole running turn ends, then runs as a turn of its own (⌘Enter).
    #[default]
    Queue,
    /// Joins the running turn at its next model step, its tools left running (Enter).
    Steer,
    /// Stops the running turn and runs next, ahead of what is queued (⌃Enter).
    Interrupt,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ChatCommand {
    /// Send a prompt: starts the host when none runs; mid-turn it goes as `mode` says.
    Send {
        prompt: PromptId,
        text: String,
        images: Vec<ImageAttachment>,
        #[serde(default)]
        mode: SendMode,
    },
    /// Send now: stop the running turn so the oldest queued prompt runs next.
    SendNow,
    /// Take back a prompt still waiting; its text returns to the composer (`ChatEvent::Returned`).
    Withdraw {
        prompt: PromptId,
    },
    /// Stop the running turn (Stop, Esc, `⌘.`, `⌃C`). Drafts and waiting prompts are kept.
    Stop,
    /// Stop one background task (`BackgroundTask::can_stop`), leaving the turn and every other task running.
    StopTask {
        task: String,
    },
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
    /// Claude's ultracode (dynamic workflows on every task) on or off, for this session only; never an effort level.
    SetUltracode {
        on: bool,
    },
    /// Codex's Fast service tier (`priority`) on or off, for this session only.
    SetFast {
        on: bool,
    },
    /// The provider an unborn session (minted by `NewSession`, its CLI never sent a prompt) runs on. Taken only while
    /// no host has run for it; after that it is refused (`ChatEvent::Refused`).
    SetProvider {
        provider: Provider,
    },
    /// Agy's session mode (`default`, `auto`, `plan`, …); Claude's permission mode.
    SetMode {
        mode: String,
    },
    /// End the host. Refused while the session awaits the user (`ChatEvent::CloseRefused`) unless `force`.
    Close {
        force: bool,
    },
    /// End the host only if it rests when this arrives, whatever the sender last saw: no turn, background work, card or
    /// waiting prompt. Only a daemon or shim that offers `wire::CLOSE_IDLE` takes it.
    CloseIdle,
    /// The snapshot a window opening this session mid-turn replays (`ChatEvent::Snapshot`), then live events above it.
    Snapshot,
    /// Prompts kept on disk when an earlier run ended with them unread; answered by `ChatEvent::Returned`.
    TakeReturned,
}

/// The model, effort, mode, ultracode and fast tier that answer next.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applied {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
    /// `None` where the CLI offers no ultracode: Agy, or a Claude model or account without it.
    #[serde(default)]
    pub ultracode: Option<bool>,
    /// `None` where the CLI or model offers no Fast service tier: Claude, Agy, or a Codex model without `priority`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast: Option<bool>,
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
    /// Waiting until the running turn ends: held by the client, or on Codex's queue.
    Queued,
    /// A steer the CLI holds until the running turn's next model step; never given back on request.
    Steering,
    /// Taken into the running turn by a steer.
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
    /// The model a session runs on when nothing picks one, as the CLI last said: Claude's `get_settings` in a run
    /// started without `--model`, agy's `session/new` before any pick is set. Its user and project settings decide it.
    #[serde(default)]
    pub default_model: Option<String>,
    /// `Some(false)` when the CLI has no queue of its own though its provider's does (a Codex without
    /// `thread/queue/*`): the client holds queued prompts until the turn ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mid_turn: Option<bool>,
}

impl ChatInfo {
    /// The cache entry a probe's answer makes beside `cached`: the probed models fill a cache that lists none, with the
    /// default model the probe names (else the cached one), keeping what a CLI said of its commands, modes and version;
    /// models a CLI reported are never replaced (`None`).
    pub fn with_probed(cached: Option<&ChatInfo>, probed: ChatInfo) -> Option<ChatInfo> {
        match cached {
            Some(cached) if !cached.models.is_empty() => None,
            Some(cached) => Some(ChatInfo {
                models: probed.models,
                default_model: probed.default_model.or_else(|| cached.default_model.clone()),
                ..cached.clone()
            }),
            None => Some(ChatInfo { session: None, ..probed }),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelChoice {
    pub id: String,
    pub label: String,
    pub efforts: Vec<String>,
    /// Who makes or serves it, where the CLI runs models of several (OpenCode's provider names).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    /// What the CLI says the model is for (Claude's `description`), beside its name in the menu.
    #[serde(default)]
    pub description: Option<String>,
    /// The versioned model an alias runs (Claude's `resolvedModel`: `opus` → `claude-opus-5-5`); none for Agy.
    #[serde(default)]
    pub resolved: Option<String>,
    /// The level the model runs at when none is picked (Codex's `defaultReasoningEffort`); none where the CLI never says.
    #[serde(default)]
    pub default_effort: Option<String>,
    /// Codex's `priority` ("Fast") tier description when the model offers it; none otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_description: Option<String>,
    /// `Some(true)` when the model's `defaultServiceTier` is `"priority"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_fast: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
    pub argument_hint: Option<String>,
    /// Other names that run it (Claude's `/review` runs `code-review`).
    #[serde(default)]
    pub aliases: Vec<String>,
    /// The CLI's own, not a folder's or the account's: still offered where another folder's list stands in.
    #[serde(default)]
    pub builtin: bool,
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
        /// The effort Claude answers the message at, from its last `get_settings`; none for Agy.
        #[serde(default)]
        effort: Option<String>,
        prompts: Vec<PromptId>,
        /// The CLI files each of the message's blocks under its own `Settled` uuid as that block finishes, in any order
        /// (Codex's rollout), so a block retires only once the transcript holds its uuid, never because a later block
        /// is on disk; otherwise the file holds the message in stream order (Claude, Agy).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        settles_each: bool,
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
    /// The tool input the CLI will save replaces the provisional JSON streamed so far.
    ToolInput {
        message_id: String,
        index: u32,
        input_json: String,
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
    /// Output after the call's input has stopped streaming.
    ToolOutputDelta {
        tool_id: String,
        text: String,
    },
    /// A complete result replaces all deltas for this call.
    ToolOutput {
        result: super::transcript::ToolResult,
    },
    /// A tool call finished.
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
    /// A turn's failure precedes its `TurnEnded` so consumers can record the cause when they finalize the outcome.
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
    /// The CLI holds `name` for the session in its own files now (Codex's `thread/name/updated`, Claude's answer to
    /// `generate_session_title`, Agy's `session_info_update`), where the list reads it.
    Named {
        name: String,
    },
    /// The settings that answer next.
    Settings(Applied),
    /// The account's limits changed, with only what the CLI named (Codex's `account/rateLimits/updated`); the hosts
    /// send it on as `Event::Usage`, never to a session.
    Usage {
        usage: crate::usage::UsageSnapshot,
    },
    /// Agy work that outlived its prompt (background command, subagent) is running (`true`) or ended on `usage_update`.
    Detached {
        active: bool,
    },
    /// Every task the CLI runs in the background now, whenever the set or what is known of one changes.
    BackgroundTasks {
        tasks: Vec<BackgroundTask>,
    },
    /// A note the CLI posts without parking the turn (Codex's `agentMessage` with `delivery: "async"`), optionally with
    /// questions the user may answer by sending a prompt; the turn runs on and no request card opens.
    AsyncNote {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        questions: Vec<AsyncQuestion>,
    },
    /// Prompts that never ran, oldest first: their texts go back into the composer ahead of its draft, their images
    /// onto its attachments. `prompts` names each one's prompt where the host knows it (one per returned prompt, in
    /// order), so it goes to the box that sent or asked for it; prompts kept on disk name none.
    Returned {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<u64>,
        returned: Vec<ReturnedPrompt>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        prompts: Vec<PromptId>,
    },
    /// The waiting prompts ↑ can take back now, oldest first, whenever the host's list changes; `waiting` counts every
    /// prompt still to run as a turn of its own (held, on its way, or on Codex's queue), withdrawable or not.
    Withdrawable {
        prompts: Vec<PromptId>,
        #[serde(default)]
        waiting: u32,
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

/// One question of an `AsyncNote` (Codex's `AsyncUserInputQuestion`): a title and the answers it suggests, if any.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsyncQuestion {
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
}

/// One row of Agy's `conversations/<id>.db` `steps` table, as Agy's driver reads it: user steps name prompts,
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
    /// A planner row's blocks as the transcript draws them, which settle the live blocks they hold.
    pub holds: Vec<StepBlock>,
}

/// One block a planner step holds, in the transcript's order: its thinking summary, its reply text, then its calls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepBlock {
    Thinking,
    Text,
    /// A tool call, by the id the wire streamed it under.
    Call(String),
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
    pub const STATUS_DONE: i64 = 3;
    pub const STATUS_CANCELED: i64 = 6;
    pub const STATUS_ERROR: i64 = 7;

    /// agy has finished writing the row.
    pub fn finished(&self) -> bool {
        matches!(self.status, AgyStep::STATUS_DONE | AgyStep::STATUS_CANCELED | AgyStep::STATUS_ERROR)
    }
}
