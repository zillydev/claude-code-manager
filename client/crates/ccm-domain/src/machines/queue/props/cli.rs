//! The model CLI's side of a turn: Agy opening its session, a prompt starting, the interrupt, the turn's end.

use super::{Harness, Wire, Written};
use crate::backend::chat::{ChatEvent, PromptStage, RunState};
use crate::machines::queue::Placement;

impl Harness {
    /// Agy's session opened: it sends the prompts it held, in order, the first as the turn and the rest as steers.
    pub(super) fn open(&mut self) {
        self.open = true;
        while let Some(i) = self.pick(0, |w| w.wire != Wire::Started) {
            self.start(i);
        }
    }

    pub(super) fn set_detached(&mut self, active: bool) {
        if self.detached != active {
            self.detached = active;
            self.feed(ChatEvent::Detached { active });
        }
    }

    /// The CLI starts the i-th written prompt (Agy and Codex steer in a steer while their turn runs).
    pub(super) fn start(&mut self, i: usize) {
        let (id, place) = (self.written[i].id.clone(), self.written[i].place);
        self.written[i].wire = Wire::Started;
        self.waiting_tasks = false;
        self.consumed.insert(id.clone());
        let steer = (self.agy || self.codex) && place == Placement::Steer && self.running;
        if !steer {
            self.set_detached(false);
        }
        if !self.running {
            self.running = true;
            self.feed(ChatEvent::Run { run: RunState::Running });
        }
        self.start_turn_if_closed();
        if !self.turn.contains(&id) {
            self.turn.push(id.clone());
        }
        self.stage(id, if steer { PromptStage::Steered } else { PromptStage::Started });
    }

    /// The interrupt as each CLI takes it. Claude asked to cancels every steer it holds; an Interrupt's waits for the
    /// stopped turn. Agy before its session opened drops what it held; Agy with no prompt RPC open cancels its detached
    /// card and work and goes idle; otherwise the open RPC replies later.
    pub(super) fn interrupted(&mut self, cancel_steers: bool, hold_queue: bool) {
        if !self.agy {
            if cancel_steers && !self.codex {
                while let Some(i) = self.pick(0, |w| w.place == Placement::Steer && w.wire != Wire::Started) {
                    let w = self.written.remove(i);
                    self.turn.retain(|t| t != &w.id);
                    self.later.push(ChatEvent::Prompt { prompt: w.id, stage: PromptStage::Cancelled });
                }
            }
            // Codex's driver lets go of the steers the last turn left unanswered, and with no other turn nothing will end.
            while let Some(i) = self.pick(0, |w| w.unanswered && w.wire != Wire::Started) {
                let w = self.written.remove(i);
                self.turn.retain(|t| t != &w.id);
                self.later.push(ChatEvent::Prompt { prompt: w.id, stage: PromptStage::Cancelled });
            }
            self.cancel_sent = hold_queue && (!self.codex || self.turn_running());
            return;
        }
        if !self.open {
            for w in std::mem::take(&mut self.written) {
                self.turn.retain(|t| t != &w.id);
                self.later.push(ChatEvent::Prompt { prompt: w.id, stage: PromptStage::Cancelled });
            }
            return;
        }
        if std::mem::take(&mut self.card) && !self.rpc_open() {
            self.turn.clear();
            self.turn_open = false;
            self.later.push(ChatEvent::Run { run: RunState::Idle });
        }
        if std::mem::take(&mut self.detached) {
            self.later.push(ChatEvent::Detached { active: false });
        }
        self.cancel_sent = self.rpc_open();
    }

    /// Codex runs no turn and starts none, but for steers the last one left unanswered.
    pub(super) fn only_unanswered(&self) -> bool {
        let starts = |w: &Written| w.wire != Wire::Started && !w.behind();
        !self.running && self.written.iter().any(|w| w.unanswered) && self.written.iter().filter(|w| starts(w)).all(|w| w.unanswered)
    }

    /// Agy and Codex say `Steering` of each steer they took into the running turn, before anything of its end.
    pub(super) fn hear_steering(&mut self) {
        let unheard = |w: &Written| w.place == Placement::Steer && w.wire == Wire::Sent && !w.crossed;
        while !self.claude()
            && let Some(i) = self.pick(0, unheard)
        {
            self.written[i].wire = Wire::Queued;
            self.stage(self.written[i].id.clone(), PromptStage::Steering);
        }
    }

    /// The turn ends. Claude's prompts complete before its `TurnEnded`; Agy's and Codex's settle after it, then what the
    /// turn never took comes back, and the oldest steer that crossed the end starts the next turn.
    pub(super) fn end_turn(&mut self, interrupted: bool) {
        self.hear_steering();
        self.ended = true;
        let mut dropped = Vec::new();
        if !self.agy {
            while let Some(i) = self.pick(0, |w| w.wire != Wire::Started && !w.behind()) {
                self.start(i);
            }
            if self.codex {
                while let Some(i) = self.pick(0, |w| w.wire != Wire::Started && w.place == Placement::Steer && !w.crossed) {
                    dropped.push(self.written.remove(i).id);
                }
            }
        } else {
            while let Some(i) = self.pick(0, |w| w.wire != Wire::Started && w.behind() && !w.crossed) {
                let w = self.written.remove(i);
                if interrupted {
                    dropped.push(w.id);
                } else {
                    self.running = true;
                    self.consumed.insert(w.id.clone());
                    self.start_turn_if_closed();
                    self.turn.push(w.id.clone());
                    self.stage(w.id, PromptStage::Steered);
                }
            }
        }
        let mut settled = Vec::new();
        while let Some(i) = self.pick(0, |w| w.wire == Wire::Started || (w.wire == Wire::Sent && !w.behind())) {
            let w = self.written.remove(i);
            self.consumed.insert(w.id.clone());
            if self.claude() {
                self.stage(w.id, PromptStage::Completed);
            } else {
                settled.push(w.id);
            }
        }
        self.running = false;
        self.waiting_tasks = false;
        self.turn_open = false;
        self.cancel_sent = false;
        self.ended = false;
        if let Some(i) = self.pick(0, |w| w.crossed && w.place == Placement::Steer) {
            self.written[i].place = Placement::Turn;
            self.written[i].late = true;
            self.turn.clear();
            self.turn_open = true;
        }
        for w in &mut self.written {
            w.crossed = false;
        }
        self.idle_due = !self.claude();
        self.feed(ChatEvent::TurnEnded { ok: !interrupted, interrupted, local: false, text: None });
        let fate = if self.agy && interrupted { PromptStage::Cancelled } else { PromptStage::Completed };
        for id in settled {
            self.stage(id, fate);
        }
        for id in dropped {
            self.stage(id, PromptStage::Cancelled);
        }
    }

    /// The `Run{Idle}` that closes a turn's end is heard, though the client may have written the next turn's prompt since.
    pub(super) fn idle(&mut self) {
        self.idle_due = false;
        self.turn.clear();
        self.feed(ChatEvent::Run { run: RunState::Idle });
        // A surviving card makes detached work stoppable again after the foreground turn.
        if self.card {
            self.set_detached(true);
        }
    }

    fn claude(&self) -> bool {
        !self.agy && !self.codex
    }
}
