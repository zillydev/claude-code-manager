//! The queue's one transition function.

use super::compose::{Direction, Recall, recall_step, return_to_box};
use super::{Capabilities, Pending, QueueEffect, QueueInput, STOP_NAMES, Stage};
use crate::backend::chat::{ChatEvent, PromptId, PromptStage, ReturnedPrompt, RunState, returned_texts};
use crate::session::Provider;

/// One session's composer draft and unanswered prompts. Pure: the host manager feeds it inputs and carries out the
/// effects `apply` returns, in order.
#[derive(Clone, Debug, PartialEq)]
pub struct Queue {
    caps: Capabilities,
    draft: String,
    recall: Option<Recall>,
    /// Oldest first; answered prompts leave it, waiting ones keep their place across a put-back.
    prompts: Vec<Pending>,
    running: bool,
    /// Agy: `session/cancel` was sent and the prompt RPC has not replied, so nothing is written.
    cancelling: bool,
    /// Agy works with no prompt RPC open (`ChatEvent::Detached`): a Stop still reaches it.
    detached: bool,
    /// The prompts of the turn on screen, newest last, for the names a Stop sends.
    turn: Vec<PromptId>,
    /// `turn`'s turn ended and no later one has been seen to start.
    turn_ended: bool,
    /// The prompt ⌃Enter sent: Send now once Claude queues it.
    armed: Option<PromptId>,
}

impl Queue {
    /// An empty queue for a session whose CLI can do `caps`.
    pub fn new(caps: Capabilities) -> Queue {
        Queue {
            caps,
            draft: String::new(),
            recall: None,
            prompts: Vec::new(),
            running: false,
            cancelling: false,
            detached: false,
            turn: Vec::new(),
            turn_ended: false,
            armed: None,
        }
    }

    /// What the session's CLI can take mid-turn, as its `Info` last said.
    pub fn capabilities(&self) -> Capabilities {
        self.caps
    }

    /// What the composer holds.
    pub fn draft(&self) -> &str {
        &self.draft
    }

    /// Unanswered prompts, oldest first.
    pub fn prompts(&self) -> &[Pending] {
        &self.prompts
    }

    /// A turn runs (or its first prompt is on its way), so Stop has something to stop.
    pub fn turn_active(&self) -> bool {
        self.running || self.prompts.iter().any(starts_turn)
    }

    /// Agy is cancelling: nothing is written until the prompt RPC open or on its way replies.
    pub fn cancelling(&self) -> bool {
        self.cancelling
    }

    /// The prompt ⌃Enter armed, until it is queued.
    pub fn armed(&self) -> Option<&PromptId> {
        self.armed.as_ref()
    }

    /// The prompts ↑ in an empty composer takes back, oldest first: those still the client's or waiting in Claude's
    /// queue and not already being withdrawn. A prompt still sending is not the CLI's to give back yet.
    pub fn withdrawable(&self) -> Vec<PromptId> {
        self.prompts.iter().filter(|p| self.can_withdraw(p)).map(|p| p.id.clone()).collect()
    }

    /// ↑ or ↓ through `entries` (`history_entries`/`session_prompts`) with the caret at byte `selection`: true when
    /// the draft changed. A recalled text the user edits stays as their draft.
    pub fn recall(&mut self, dir: Direction, selection: (usize, usize), entries: &[String]) -> bool {
        let Some(step) = recall_step(dir, &self.draft, selection, entries, self.recall.as_ref()) else { return false };
        self.draft = step.text;
        self.recall = step.recall;
        true
    }

    /// Applies one input at `now_ms` and returns what to tell the driver, in order.
    pub fn apply(&mut self, input: QueueInput, now_ms: u64) -> Vec<QueueEffect> {
        let mut out = Vec::new();
        match input {
            QueueInput::Submit { prompt, text, images } => {
                self.draft.clear();
                self.recall = None;
                let pending = Pending {
                    id: prompt,
                    text,
                    images,
                    stage: Stage::Held,
                    behind: false,
                    taken_ms: None,
                    steered: false,
                    withdrawing: false,
                };
                self.prompts.push(pending);
            }
            QueueInput::SendNow => self.send_now(None, &mut out),
            QueueInput::Arm { prompt } => self.send_now(Some(prompt), &mut out),
            QueueInput::Withdraw { prompt } => self.withdraw(&prompt, &mut out),
            QueueInput::Stop => self.stop(&mut out),
            QueueInput::EditDraft { text } => self.draft = text,
            QueueInput::Close | QueueInput::Quit => self.end_host(&mut out),
            QueueInput::Event(event) => self.event(event, now_ms, &mut out),
        }
        // Agy's cancel ends with its prompt RPC's reply; with none open or on its way (a Stop before the session opened,
        // on a detached card) nothing will reply, and the next prompt must not wait for it.
        if !self.running && !self.prompts.iter().any(|p| matches!(p.stage, Stage::Sending | Stage::Queued)) {
            self.cancelling = false;
        }
        self.flush(now_ms, &mut out);
        out
    }

    fn event(&mut self, event: ChatEvent, now_ms: u64, out: &mut Vec<QueueEffect>) {
        match event {
            ChatEvent::Info { info } => self.caps = Capabilities::of(&info),
            ChatEvent::Run { run: RunState::Idle } => {
                self.running = false;
                self.turn.clear();
                self.turn_ended = false;
                // Idle means no turn: nothing taken can be put back any more, and what Agy let go goes back together.
                let (returning, rest) = std::mem::take(&mut self.prompts).into_iter().partition(|p| p.stage == Stage::Returning);
                self.prompts = rest;
                self.prompts.retain(|p| p.stage != Stage::Taken);
                self.give_back(returning, out);
            }
            ChatEvent::Run { .. } => self.running = true,
            ChatEvent::Prompt { prompt, stage } => self.stage(&prompt, stage, now_ms, out),
            // Names only: a stream with no prompt RPC behind it (Agy's detached work) must not hold prompts back.
            ChatEvent::StreamStart { prompts, .. } => {
                if !prompts.is_empty() {
                    self.join_turn(&prompts);
                } else if self.turn_ended {
                    self.turn.clear();
                    self.turn_ended = false;
                }
            }
            ChatEvent::TurnEnded { .. } => {
                self.running = false;
                self.turn_ended = true;
                self.cancelling = false;
                // Agy's prompt RPC replies with the turn's end, even when nothing said its prompt started. Claude always reports
                // `Started`, and a turn of its own (a background task's) ends with the next prompt still waiting.
                if self.caps.provider == Provider::Agy {
                    for p in self.prompts.iter_mut().filter(|p| starts_turn(p)) {
                        p.stage = Stage::Taken;
                    }
                }
            }
            ChatEvent::Detached { active } => self.detached = active,
            ChatEvent::Exit { .. } => self.end_host(out),
            _ => {}
        }
    }

    fn stage(&mut self, id: &PromptId, stage: PromptStage, now_ms: u64, out: &mut Vec<QueueEffect>) {
        // The CLI can only speak of a prompt it was given; a held one has not been.
        let Some(at) = self.prompts.iter().position(|p| &p.id == id && p.stage != Stage::Held) else { return };
        match stage {
            PromptStage::Sending => {}
            // A steer is the turn's for good: a `Queued` heard after it (a host's late word) never puts it back.
            PromptStage::Queued if self.prompts[at].steered => {}
            PromptStage::Queued => {
                let p = &mut self.prompts[at];
                if p.stage == Stage::Taken {
                    // A put-back (Claude requeues only prompts written behind): waiting again, no longer one of the turn's.
                    p.taken_ms = None;
                    self.turn.retain(|t| t != id);
                }
                p.stage = Stage::Queued;
                if self.armed.as_ref() == Some(id) {
                    self.armed = None;
                    out.push(QueueEffect::SendNow);
                }
            }
            PromptStage::Started | PromptStage::Steered => {
                let p = &mut self.prompts[at];
                p.stage = Stage::Taken;
                p.steered |= stage == PromptStage::Steered;
                p.withdrawing = false;
                p.taken_ms.get_or_insert(now_ms);
                self.running = true;
                self.disarm(id);
                self.join_turn(std::slice::from_ref(id));
            }
            PromptStage::Completed => {
                self.prompts.remove(at);
                self.disarm(id);
            }
            // Agy names each prompt of an ended turn on its own: those it never took go back together once it is idle.
            PromptStage::Cancelled if self.caps.provider == Provider::Agy && self.turn_ended && self.prompts[at].stage != Stage::Taken => {
                self.prompts[at].stage = Stage::Returning;
                self.disarm(id);
            }
            PromptStage::Cancelled => {
                let p = self.prompts.remove(at);
                self.disarm(id);
                // Cancelled before it ever started (a withdraw, a cancelled queue): the user gets it back.
                if p.stage != Stage::Taken {
                    self.give_back(vec![p], out);
                }
            }
        }
    }

    fn send_now(&mut self, arm: Option<PromptId>, out: &mut Vec<QueueEffect>) {
        match self.caps.provider {
            // Claude stops the turn so its queue runs; Codex steers what waits into the running turn.
            Provider::Claude | Provider::Codex => {
                // Only a prompt waiting behind is armed: a Send now for a turn's own prompt (sent idle, or taken) would stop it.
                let stage = |id: &PromptId| self.prompts.iter().find(|p| &p.id == id && p.behind).map(|p| p.stage);
                match arm {
                    Some(id) if stage(&id) == Some(Stage::Sending) => self.armed = Some(id),
                    Some(id) if stage(&id) == Some(Stage::Queued) => out.push(QueueEffect::SendNow),
                    Some(_) => {}
                    None if self.prompts.iter().any(|p| p.stage == Stage::Queued) => out.push(QueueEffect::SendNow),
                    None => {}
                }
            }
            // Agy has no queue to deliver: Send now stops the turn, and the held prompts go once its prompt replies.
            Provider::Agy => {
                let held = self.prompts.iter().any(|p| p.stage == Stage::Held && arm.as_ref().is_none_or(|id| &p.id == id));
                if held {
                    self.stop(out);
                }
            }
        }
    }

    fn withdraw(&mut self, id: &PromptId, out: &mut Vec<QueueEffect>) {
        let Some(at) = self.prompts.iter().position(|p| &p.id == id) else { return };
        if !self.can_withdraw(&self.prompts[at]) {
            return;
        }
        if self.prompts[at].stage == Stage::Held {
            let p = self.prompts.remove(at);
            self.give_back(vec![p], out);
        } else {
            self.prompts[at].withdrawing = true;
            out.push(QueueEffect::Withdraw { prompt: id.clone() });
        }
    }

    fn can_withdraw(&self, p: &Pending) -> bool {
        match p.stage {
            Stage::Held => true,
            // Claude queues every prompt it reads; one sent idle is its next turn, not a queue row to take back.
            Stage::Queued => self.caps.provider != Provider::Agy && p.behind && !p.withdrawing,
            Stage::Sending | Stage::Taken | Stage::Returning => false,
        }
    }

    fn stop(&mut self, out: &mut Vec<QueueEffect>) {
        if self.cancelling {
            return;
        }
        if !self.turn_active() {
            // Agy's background work outlived its turn: `session/cancel` stops it, and no prompt RPC will reply to it.
            if self.detached {
                out.push(QueueEffect::Interrupt { for_prompts: Vec::new() });
            }
            return;
        }
        let from = self.turn.len().saturating_sub(STOP_NAMES);
        out.push(QueueEffect::Interrupt { for_prompts: self.turn[from..].to_vec() });
        // Agy's `wait-for-prompt`: the turn is over only when its prompt RPC replies.
        self.cancelling = self.caps.provider == Provider::Agy;
    }

    /// Writes held prompts, oldest first, as far as the CLI can take them now.
    fn flush(&mut self, now_ms: u64, out: &mut Vec<QueueEffect>) {
        for at in 0..self.prompts.len() {
            if self.prompts[at].stage != Stage::Held {
                continue;
            }
            let behind = self.running || self.prompts.iter().any(|p| matches!(p.stage, Stage::Sending | Stage::Queued));
            if self.cancelling || (behind && !self.caps.writes_mid_turn) {
                return;
            }
            let p = &mut self.prompts[at];
            p.stage = Stage::Sending;
            p.behind = behind;
            if !behind {
                // Nothing runs and nothing waits: this prompt is the next turn, taken as it is sent. Until it starts, a Stop is
                // a bare interrupt: naming it would spare a turn the CLI runs of its own meanwhile.
                p.taken_ms = Some(now_ms);
                self.turn.clear();
                self.turn_ended = false;
            }
            out.push(QueueEffect::Write { prompt: p.id.clone(), text: p.text.clone(), images: p.images.clone(), behind });
        }
    }

    /// The host is gone or going: every prompt it never took returns to the draft, in order.
    fn end_host(&mut self, out: &mut Vec<QueueEffect>) {
        let unread = std::mem::take(&mut self.prompts).into_iter().filter(|p| p.stage != Stage::Taken).collect();
        self.give_back(unread, out);
        self.running = false;
        self.cancelling = false;
        self.detached = false;
        self.turn.clear();
        self.turn_ended = false;
        self.armed = None;
    }

    fn give_back(&mut self, prompts: Vec<Pending>, out: &mut Vec<QueueEffect>) {
        if prompts.is_empty() {
            return;
        }
        let (ids, returned): (Vec<PromptId>, Vec<ReturnedPrompt>) =
            prompts.into_iter().map(|p| (p.id, ReturnedPrompt { text: p.text, images: p.images })).unzip();
        // A prompt that never ran is no turn's: a Stop must not name it.
        self.turn.retain(|t| !ids.contains(t));
        self.draft = return_to_box(&self.draft, &returned_texts(&returned));
        out.push(QueueEffect::ReturnToComposer { prompts: ids, returned });
    }

    fn join_turn(&mut self, ids: &[PromptId]) {
        if self.turn_ended {
            self.turn.clear();
            self.turn_ended = false;
        }
        for id in ids {
            if !self.turn.contains(id) {
                self.turn.push(id.clone());
            }
        }
    }

    fn disarm(&mut self, id: &PromptId) {
        if self.armed.as_ref() == Some(id) {
            self.armed = None;
        }
    }
}

/// A prompt written as the next turn's start that the CLI has not yet taken.
fn starts_turn(p: &Pending) -> bool {
    !p.behind && matches!(p.stage, Stage::Sending | Stage::Queued)
}
