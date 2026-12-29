//! Queue, steer and interrupt: one session's composer draft and the prompts it sent that the CLI has not yet taken.
//!
//! `Queue::apply` takes what the user did and what the driver reported, and answers what to tell the driver. A prompt
//! sent mid-turn goes as its `SendMode` says, the same on every CLI: Queue waits for the whole turn to end (held by the
//! client, or on Codex's own queue), Steer joins the running turn (held like Queue where the CLI cannot steer), and
//! Interrupt stops the turn and runs next, ahead of what is queued. Stop interrupts the running turn by name and keeps
//! the draft and the queue; a steer the CLI has not read yet comes back to the box. While a cancel settles (always on
//! Agy and OpenCode, and for an Interrupt) nothing is written until the stopped turn ends. Every prompt the CLI never took goes back
//! into the draft exactly once, oldest first, when the host exits, is closed or the app quits, so a prompt is never
//! lost and never both answered and returned.

mod compose;
mod reducer;

#[cfg(test)]
mod props;
#[cfg(test)]
mod tests;

pub use compose::{Direction, Recall, RecallStep, Timed, history_entries, recall_step, return_to_box, session_prompts};
pub use reducer::Queue;

use crate::backend::chat::{Activity, ChatEvent, ChatInfo, ImageAttachment, PromptId, PromptStage, ReturnedPrompt, RunState, SendMode};
use crate::session::Provider;

/// How many of the running turn's prompts an interrupt names (Claude's `for_user_message_uuids`).
pub const STOP_NAMES: usize = 8;

/// What the session's CLI can do with a prompt written while a turn runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub provider: Provider,
    /// The CLI takes a prompt into the running turn at its next model step: Claude, Codex, OpenCode, Agy >= 1.5.0. Without it a
    /// steer waits for the turn's end like a queued prompt.
    pub steers: bool,
    /// The CLI keeps a queue of its own that starts a prompt once the running turn ends (Codex's `thread/queue/*`);
    /// without one the client holds queued prompts until then.
    pub queues: bool,
    /// A Stop settles only with the stopped turn's end (Agy's prompt RPC replies then; OpenCode's names no turn, so it
    /// would stop a later one), so nothing is written before it.
    pub settles_stop: bool,
    /// The CLI keeps a steer the turn never read on its own queue, to run next (Claude). Any other lets go of it as the
    /// turn ends.
    pub requeues_steers: bool,
}

impl Capabilities {
    pub fn claude() -> Capabilities {
        Capabilities { provider: Provider::Claude, steers: true, queues: false, settles_stop: false, requeues_steers: true }
    }

    /// Agy steers from 1.5.0 on; an unknown or unreadable version is held to the older, one-turn-at-a-time rule.
    pub fn agy(version: Option<&str>) -> Capabilities {
        let steers = version.is_some_and(|v| at_least(v, (1, 5)));
        Capabilities { provider: Provider::Agy, steers, queues: false, settles_stop: true, requeues_steers: false }
    }

    /// Codex steers the running turn (`turn/steer`) and queues on its thread (`thread/queue/add`).
    pub fn codex() -> Capabilities {
        Capabilities { provider: Provider::Codex, steers: true, queues: true, settles_stop: false, requeues_steers: false }
    }

    /// OpenCode takes a prompt into the running turn. Its own queue starts by itself after a failed turn, so the client
    /// holds queued prompts.
    pub fn opencode() -> Capabilities {
        Capabilities { provider: Provider::OpenCode, steers: true, queues: false, settles_stop: true, requeues_steers: false }
    }

    /// The capabilities of `provider` at `version`, before its CLI said more.
    pub fn for_provider(provider: Provider, version: Option<&str>) -> Capabilities {
        match provider {
            Provider::Claude => Capabilities::claude(),
            Provider::Agy => Capabilities::agy(version),
            Provider::Codex => Capabilities::codex(),
            Provider::OpenCode => Capabilities::opencode(),
        }
    }

    /// The capabilities a CLI's `ChatInfo` names: its provider's at its version, without a queue if it said it has none.
    pub fn of(info: &ChatInfo) -> Capabilities {
        let caps = Capabilities::for_provider(info.provider, info.version.as_deref());
        Capabilities { queues: caps.queues && info.mid_turn != Some(false), ..caps }
    }
}

/// Whether a dotted version (`1.5.21`, `agy 1.5.0-beta`) is at least `major.minor`.
pub fn at_least(version: &str, (major, minor): (u64, u64)) -> bool {
    let token = version.split_whitespace().last().unwrap_or_default().trim_start_matches('v');
    let mut parts = token.split('.').map(|part| {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<u64>().ok()
    });
    let Some(Some(have_major)) = parts.next() else { return false };
    let have_minor = parts.next().flatten().unwrap_or(0);
    (have_major, have_minor) >= (major, minor)
}

/// Agy keeps its RPC open while the parent trajectory is idle and waits for background tasks.
pub const WAITING_TASKS: &str = "waiting_tasks";

/// What a composer send would join. An open RPC still owns the turn even when it needs no Stop button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ComposerTurn {
    #[default]
    Idle,
    Foreground,
    WaitingOnTasks,
}

impl ComposerTurn {
    pub fn of(run: RunState, pending: bool, activity: Option<&Activity>, info: Option<&ChatInfo>) -> Self {
        match run {
            RunState::Idle if !pending => Self::Idle,
            RunState::Running
                if activity.and_then(|a| a.label.as_deref()) == Some(WAITING_TASKS)
                    && info.is_some_and(|i| i.provider == Provider::Agy && Capabilities::of(i).steers) =>
            {
                Self::WaitingOnTasks
            }
            _ => Self::Foreground,
        }
    }

    /// A concurrent prompt takes over the waiting RPC without cancelling its background tasks.
    pub fn send_mode(self, mode: SendMode) -> SendMode {
        if self == Self::WaitingOnTasks { SendMode::Steer } else { mode }
    }
}

/// Where a prompt is, as the queue sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    /// Kept client-side: queued until the running turn ends, or waiting for a cancel to settle.
    Held,
    /// Written to the CLI, nothing heard of it yet.
    Sending,
    /// In the CLI's hands behind the running turn: on Codex's queue, or a steer not yet read (also after a put-back).
    Queued,
    /// The CLI took it: started its turn, joined the running one, or steered it.
    Taken,
    /// The CLI let it go untaken: it returns to the box as soon as nothing let go with it is still to be named, in send
    /// order, as one hand-back.
    Returning,
}

/// A prompt the session sent that is not yet answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub id: PromptId,
    pub text: String,
    pub images: Vec<ImageAttachment>,
    pub stage: Stage,
    /// What it does mid-turn, as sent; a steer Codex refused for its turn becomes a queued prompt.
    pub mode: SendMode,
    /// Written while a turn ran or another prompt waited: a steer or a queue row, not a turn's start.
    pub behind: bool,
    /// When the CLI took it, epoch ms: at its write when it starts a turn, else at its `Started`. A put-back clears it.
    pub taken_ms: Option<u64>,
    /// A steer took it into the running turn: it is the turn's for good, never put back.
    pub steered: bool,
    /// A Stop, or the end of a turn on a CLI that keeps no steer past it, reached it, and the CLI is to say its fate.
    pub settling: bool,
    /// A steer whose turn ended before Codex answered it: no turn is known to start for it.
    pub unanswered: bool,
    /// A withdraw is in flight, so a second one sends nothing.
    pub withdrawing: bool,
    /// The windows were last told it waits as `Queued`, which no CLI says of a prompt the client holds.
    pub announced: bool,
}

/// Where a prompt written to the CLI goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Placement {
    /// A turn of its own: nothing runs, or the running turn was stopped for it.
    Turn,
    /// A turn of its own written while another Interrupt's prompt still waits to follow it: Codex keeps its queue
    /// paused through it, so no queued row runs between the two.
    Ahead,
    /// Into the running turn at its next model step (Claude's requeue-flagged line, Agy's concurrent prompt, Codex's
    /// `turn/steer`).
    Steer,
    /// Onto the CLI's own queue behind the running turn (Codex's `thread/queue/add`).
    Queue,
}

impl Placement {
    /// It starts a turn of its own rather than joining or waiting behind one.
    pub fn starts_turn(self) -> bool {
        matches!(self, Placement::Turn | Placement::Ahead)
    }
}

/// What the queue is told: the user's actions and the driver's events.
#[derive(Clone, Debug, PartialEq)]
pub enum QueueInput {
    /// The composer's text was sent as `prompt`, to go as `mode` says: the draft empties.
    Submit { prompt: PromptId, text: String, images: Vec<ImageAttachment>, mode: SendMode },
    /// Send now: stop the turn so the oldest queued prompt runs next. Nothing when nothing is queued.
    SendNow,
    /// Take back a prompt still queued; its text returns to the draft once the CLI lets it go.
    Withdraw { prompt: PromptId },
    /// Stop, Esc, `⌘.`, `⌃C`: interrupt the running turn. The draft and the queue are kept.
    Stop,
    /// The user typed: the draft is now `text`.
    EditDraft { text: String },
    /// The client is ending the host (Close, the window's close).
    Close,
    /// The app is quitting (`on_quit`): every waiting prompt returns before it exits.
    Quit,
    /// What the session's driver reported. Only `Info`, `Run`, `Activity`, `Prompt`, `StreamStart`, `TurnEnded`, `Detached` and `Exit` matter.
    Event(ChatEvent),
}

/// What the queue tells the host manager to do. `Write`, `Interrupt` and `Withdraw` are each one `ccm_core` `DriverInput`.
#[derive(Clone, Debug, PartialEq)]
pub enum QueueEffect {
    /// `DriverInput::Prompt`.
    Write { prompt: PromptId, text: String, images: Vec<ImageAttachment>, place: Placement },
    /// `DriverInput::Interrupt`, naming at most `STOP_NAMES` of the running turn's newest started prompts (none when
    /// unknown). `cancel_steers`: steers the CLI has not read yet are cancelled back to the box (Claude's
    /// `cancel_queued`). `hold_queue`: an Interrupt's prompt runs next, so Codex leaves its queue paused.
    Interrupt { for_prompts: Vec<PromptId>, cancel_steers: bool, hold_queue: bool },
    /// `DriverInput::Withdraw` (Codex's `thread/queue/delete`).
    Withdraw { prompt: PromptId },
    /// The windows hear `prompt` is at `stage`, which no CLI will say (a prompt the client holds queued).
    Announce { prompt: PromptId, stage: PromptStage },
    /// These prompts never ran: their texts and images, oldest first, the texts already joined ahead of the draft
    /// (`ChatEvent::Returned`).
    ReturnToComposer { prompts: Vec<PromptId>, returned: Vec<ReturnedPrompt> },
}
