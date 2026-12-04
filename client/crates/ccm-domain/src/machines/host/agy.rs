//! Agy's two turn quirks (`kb/agents/agy-acp-protocol.md`): background work (non-daemon commands, timers, subagents)
//! outlives the `session/prompt` RPC and reports through detached `session/update`s until a `usage_update`; and agy
//! answers an upstream API error with `stopReason: "end_turn"`, so only the conversation's step rows say a turn failed.

mod failure;

use crate::backend::chat::{AgyStep, ChatEvent, TurnFailure};

/// What the Agy driver saw on the wire, as the continuation reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgyWire {
    /// A `session/prompt` RPC went out (a turn's first prompt or a mid-turn steer).
    PromptSent,
    /// A `session/prompt` RPC replied (any stop reason).
    PromptReplied,
    /// Agent work: an `agent_message_chunk`, `agent_thought_chunk`, `tool_call`, `tool_call_update` or `plan` update, or a
    /// `session/request_permission` / `elicitation` request.
    Work,
    /// A `usage_update`: agy's end of a reply, its detached ones included.
    Usage,
    /// A metadata update (`available_commands_update`, `session_info_update`, `current_mode_update`): agy sends these at
    /// start and after a turn with no prompt open, so they never mean background work.
    Meta,
    /// The CLI exited.
    Exit,
}

/// Tracks whether Agy works with no prompt RPC open (a detached continuation), for the activity row's `background`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AgyContinuation {
    in_flight: u32,
    detached: bool,
}

impl AgyContinuation {
    /// No prompt RPC open, nothing detached.
    pub fn new() -> AgyContinuation {
        AgyContinuation::default()
    }

    /// Folds one wire fact; returns `ChatEvent::Detached` when detached work starts or ends.
    pub fn step(&mut self, wire: AgyWire) -> Option<ChatEvent> {
        match wire {
            // A new turn takes over from any detached stretch: what follows is the turn's.
            AgyWire::PromptSent => {
                self.in_flight += 1;
                self.set(false)
            }
            AgyWire::PromptReplied => {
                self.in_flight = self.in_flight.saturating_sub(1);
                None
            }
            // The `usage_update` that closes a reply also closes the detached work it reported.
            AgyWire::Usage | AgyWire::Exit => self.set(false),
            AgyWire::Work if self.in_flight == 0 => self.set(true),
            AgyWire::Work | AgyWire::Meta => None,
        }
    }

    /// Whether detached work runs (the activity row shows `background`).
    pub fn is_detached(&self) -> bool {
        self.detached
    }

    /// Whether a prompt RPC is open (a turn runs).
    pub fn in_turn(&self) -> bool {
        self.in_flight > 0
    }

    fn set(&mut self, active: bool) -> Option<ChatEvent> {
        (self.detached != active).then(|| {
            self.detached = active;
            ChatEvent::Detached { active }
        })
    }
}

/// Whether a settled Agy turn failed. `baseline_idx` is `max(idx)` read before the turn's first prompt went out, `steps`
/// the rows read once it ended, `stop_reason` the RPC's. Only the turn's LAST row decides: a type-17 row (or an errored
/// planner row) followed by later rows was a transient retry the turn recovered from. `refusal` is agy's one honest
/// stop reason, for an exhausted quota. `now_ms` turns a relative reset delay into `resets_at`. The caller fills
/// `prompts` with the turn's prompts.
pub fn classify_agy_turn(baseline_idx: i64, steps: &[AgyStep], stop_reason: &str, now_ms: u64) -> Option<TurnFailure> {
    if stop_reason == "cancelled" {
        return None;
    }
    let last = steps.iter().filter(|s| s.idx > baseline_idx).max_by_key(|s| s.idx);
    let failed = last.filter(|s| {
        s.step_type == AgyStep::ERROR_MESSAGE || (s.step_type == AgyStep::PLANNER_RESPONSE && s.status == AgyStep::STATUS_ERROR)
    });
    let text = failed.and_then(|s| s.error.as_deref());
    let refusal = stop_reason == "refusal";
    if failed.is_none() && !refusal {
        return None;
    }
    let mut out = failure::parse(text.unwrap_or(""), now_ms);
    if refusal {
        out.kind = TurnFailure::QUOTA_EXHAUSTED.to_string();
    }
    out.stop_reason = Some(stop_reason.to_string());
    if out.message.is_empty() {
        out.message = if refusal { "The model's quota is exhausted." } else { "The model's API returned an error." }.to_string();
    }
    Some(out)
}
