//! Queue, steer and interrupt: one session's composer draft and the prompts it sent that the CLI has not yet taken.
//!
//! `Queue::apply` takes what the user did and what the driver reported, and answers what to tell the driver. Mid-turn
//! sends queue on Claude and Codex and steer on Agy >= 1.5.0; an older Agy, or a Codex without a queue, gets them one
//! turn at a time. Stop interrupts the running turn by name and never touches the draft or what waits; on Agy it waits
//! for the reply of a prompt RPC open or on its way before writing again, and with no turn running it ends Agy's
//! detached work. Every prompt the CLI never took goes back into the draft exactly once, oldest first, when the host
//! exits, is closed or the app quits, so a prompt is never lost and never both answered and returned.

mod compose;
mod reducer;

#[cfg(test)]
mod props;
#[cfg(test)]
mod tests;

pub use compose::{Direction, Recall, RecallStep, Timed, history_entries, recall_step, return_to_box, session_prompts};
pub use reducer::Queue;

use crate::backend::chat::{ChatEvent, ChatInfo, ImageAttachment, PromptId, ReturnedPrompt};
use crate::session::Provider;

/// How many of the running turn's prompts an interrupt names (Claude's `for_user_message_uuids`).
pub const STOP_NAMES: usize = 8;

/// What the session's CLI can do with a prompt written while a turn runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    pub provider: Provider,
    /// A prompt written mid-turn is taken by the CLI: Claude queues it, Agy >= 1.5.0 steers the turn with it. Without
    /// it the client holds the prompt until the turn ends.
    pub writes_mid_turn: bool,
}

impl Capabilities {
    /// Claude queues every mid-turn prompt itself.
    pub fn claude() -> Capabilities {
        Capabilities { provider: Provider::Claude, writes_mid_turn: true }
    }

    /// Agy steers from 1.5.0 on; an unknown or unreadable version is held to the older, one-turn-at-a-time rule.
    pub fn agy(version: Option<&str>) -> Capabilities {
        Capabilities { provider: Provider::Agy, writes_mid_turn: version.is_some_and(|v| at_least(v, (1, 5))) }
    }

    /// Codex queues a mid-turn prompt on its thread (`thread/queue/add`), starts it as the next turn, and steers the
    /// running turn with what Send now delivers (`turn/steer`).
    pub fn codex() -> Capabilities {
        Capabilities { provider: Provider::Codex, writes_mid_turn: true }
    }

    /// The capabilities of `provider` at `version`, before its CLI said more.
    pub fn for_provider(provider: Provider, version: Option<&str>) -> Capabilities {
        match provider {
            Provider::Claude => Capabilities::claude(),
            Provider::Agy => Capabilities::agy(version),
            Provider::Codex => Capabilities::codex(),
        }
    }

    /// The capabilities a CLI's `ChatInfo` names: its provider's at its version, unless it said it takes nothing
    /// mid-turn.
    pub fn of(info: &ChatInfo) -> Capabilities {
        let caps = Capabilities::for_provider(info.provider, info.version.as_deref());
        Capabilities { writes_mid_turn: caps.writes_mid_turn && info.mid_turn != Some(false), ..caps }
    }
}

/// Whether a dotted version (`1.5.21`, `agy 1.5.0-beta`) is at least `major.minor`.
fn at_least(version: &str, (major, minor): (u64, u64)) -> bool {
    let token = version.split_whitespace().last().unwrap_or_default().trim_start_matches('v');
    let mut parts = token.split('.').map(|part| {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<u64>().ok()
    });
    let Some(Some(have_major)) = parts.next() else { return false };
    let have_minor = parts.next().flatten().unwrap_or(0);
    (have_major, have_minor) >= (major, minor)
}

/// Where a prompt is, as the queue sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    /// Kept client-side: an Agy turn runs that cannot be steered, or an Agy cancel awaits its prompt's reply.
    Held,
    /// Written to the CLI, nothing heard of it yet.
    Sending,
    /// Waiting behind the running turn in Claude's queue (also after a put-back).
    Queued,
    /// The CLI took it: started its turn, joined the running one, or steered it.
    Taken,
    /// Agy let it go untaken as its turn ended (a steer it never took in): it returns to the box once the turn is idle,
    /// with the turn's other such prompts in send order, as one hand-back.
    Returning,
}

/// A prompt the session sent that is not yet answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub id: PromptId,
    pub text: String,
    pub images: Vec<ImageAttachment>,
    pub stage: Stage,
    /// Written while a turn ran or another prompt waited: a queue row (Claude) or a steer (Agy), not a turn's start.
    pub behind: bool,
    /// When the CLI took it, epoch ms: at its write when it starts a turn, else at its `Started`. A put-back clears it.
    pub taken_ms: Option<u64>,
    /// A steer took it into the running turn: it is the turn's for good, never put back.
    pub steered: bool,
    /// A withdraw is in flight, so a second one sends nothing.
    pub withdrawing: bool,
}

/// What the queue is told: the user's actions and the driver's events.
#[derive(Clone, Debug, PartialEq)]
pub enum QueueInput {
    /// The composer's text was sent as `prompt`: the draft empties.
    Submit { prompt: PromptId, text: String, images: Vec<ImageAttachment> },
    /// Send now: stop the turn so the waiting prompts run now. Nothing when nothing waits.
    SendNow,
    /// ⌃Enter sent `prompt`: Send now as soon as it waits in the queue. A prompt that starts its own turn is never armed.
    Arm { prompt: PromptId },
    /// Take back a prompt still waiting; its text returns to the draft once the CLI lets it go.
    Withdraw { prompt: PromptId },
    /// Stop, Esc, `⌘.`, `⌃C`: interrupt the running turn. The draft and the waiting prompts are kept.
    Stop,
    /// The user typed: the draft is now `text`.
    EditDraft { text: String },
    /// The client is ending the host (Close, the window's close).
    Close,
    /// The app is quitting (`on_quit`): every waiting prompt returns before it exits.
    Quit,
    /// What the session's driver reported. Only `Info`, `Run`, `Prompt`, `StreamStart`, `TurnEnded`, `Detached` and `Exit` matter.
    Event(ChatEvent),
}

/// What the queue tells the host manager to do. Every variant but `ReturnToComposer` is one `ccm_core` `DriverInput`.
#[derive(Clone, Debug, PartialEq)]
pub enum QueueEffect {
    /// `DriverInput::Prompt`. `behind`: a turn runs or a prompt waits, so Claude flags it for requeue and Agy steers.
    Write { prompt: PromptId, text: String, images: Vec<ImageAttachment>, behind: bool },
    /// `DriverInput::Interrupt`, naming at most `STOP_NAMES` of the running turn's newest started prompts (none when unknown).
    Interrupt { for_prompts: Vec<PromptId> },
    /// `DriverInput::SendNow` (Claude only).
    SendNow,
    /// `DriverInput::Withdraw` (Claude's `cancel_async_message`).
    Withdraw { prompt: PromptId },
    /// These prompts never ran: their texts and images, oldest first, the texts already joined ahead of the draft
    /// (`ChatEvent::Returned`).
    ReturnToComposer { prompts: Vec<PromptId>, returned: Vec<ReturnedPrompt> },
}
