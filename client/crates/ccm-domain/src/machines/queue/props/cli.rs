//! The model CLI's side of a turn: Agy opening its session, a prompt starting, the interrupt, the turn's end.

use super::{Harness, Wire};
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
            self.cancel_sent = hold_queue;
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

    // Agy reports dropped steers after TurnEnded, so a new turn can start before their cancellations arrive.
    pub(super) fn end_turn(&mut self, interrupted: bool) {
        if !self.agy {
            while let Some(i) = self.pick(0, |w| w.wire != Wire::Started && !w.behind()) {
                self.start(i);
            }
            if self.codex {
                while let Some(i) = self.pick(0, |w| w.wire != Wire::Started && w.place == Placement::Steer) {
                    let w = self.written.remove(i);
                    self.later.push(ChatEvent::Prompt { prompt: w.id, stage: PromptStage::Cancelled });
                }
            }
        } else {
            while let Some(i) = self.pick(0, |w| w.wire != Wire::Started && w.behind()) {
                let w = self.written.remove(i);
                if interrupted {
                    // agy names what it never took only after the turn's end, as its prompt RPCs reply.
                    self.later.push(ChatEvent::Prompt { prompt: w.id, stage: PromptStage::Cancelled });
                } else {
                    self.running = true;
                    self.consumed.insert(w.id.clone());
                    self.start_turn_if_closed();
                    self.turn.push(w.id.clone());
                    self.stage(w.id, PromptStage::Steered);
                }
            }
        }
        while let Some(i) = self.pick(0, |w| w.wire == Wire::Started) {
            let w = self.written.remove(i);
            self.stage(w.id, PromptStage::Completed);
        }
        while let Some(i) = self.pick(0, |w| w.wire == Wire::Sent && !w.behind()) {
            let w = self.written.remove(i);
            self.consumed.insert(w.id);
        }
        self.running = false;
        self.waiting_tasks = false;
        self.turn_open = false;
        self.cancel_sent = false;
        let fates = std::mem::take(&mut self.later);
        self.feed(ChatEvent::TurnEnded { ok: !interrupted, interrupted, local: false, text: None });
        for event in fates {
            self.feed(event);
        }
        // A surviving card makes detached work stoppable again after the foreground turn.
        if self.card {
            self.set_detached(true);
        }
    }
}
