//! The model CLI's side of a turn: Agy opening its session, a prompt starting, the interrupt, the turn's end.

use super::{Harness, Wire};
use crate::backend::chat::{ChatEvent, PromptStage, RunState};

impl Harness {
    /// Agy's session opened: it sends the prompts it held, in order, the first as the turn and the rest as steers.
    pub(super) fn open(&mut self) {
        self.open = true;
        while let Some(i) = self.pick(0, |w| w.wire != Wire::Started) {
            self.start(i);
        }
    }

    /// The CLI starts the i-th written prompt (Agy steers in one written behind while its turn runs).
    pub(super) fn start(&mut self, i: usize) {
        let (id, behind) = (self.written[i].id.clone(), self.written[i].behind);
        self.written[i].wire = Wire::Started;
        self.consumed.insert(id.clone());
        let steer = (self.agy || self.codex) && behind && self.running;
        if self.detached && !steer {
            self.detached = false;
            self.feed(ChatEvent::Detached { active: false });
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

    /// The interrupt as each CLI takes it. Agy before its session opened drops what it held; Agy with no prompt RPC
    /// open cancels its detached card and work and goes idle; otherwise the open RPC replies later.
    pub(super) fn interrupted(&mut self) {
        if !self.agy {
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

    /// The running turn ends: Claude starts a starter it has not yet reported, Agy reports each steer's fate, the
    /// started prompts complete, Agy's starters are answered by the prompt RPC's reply, then `TurnEnded`. The model
    /// withdraws a detached card with the turn that ran over it.
    pub(super) fn end_turn(&mut self, interrupted: bool) {
        if !self.agy {
            while let Some(i) = self.pick(0, |w| w.wire != Wire::Started && !w.behind) {
                self.start(i);
            }
        } else {
            while let Some(i) = self.pick(0, |w| w.wire != Wire::Started && w.behind) {
                let w = self.written.remove(i);
                if interrupted {
                    self.stage(w.id, PromptStage::Cancelled);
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
        while let Some(i) = self.pick(0, |w| w.wire == Wire::Sent && !w.behind) {
            let w = self.written.remove(i);
            self.consumed.insert(w.id);
        }
        self.running = false;
        self.turn_open = false;
        self.card = false;
        self.cancel_sent = false;
        self.feed(ChatEvent::TurnEnded { ok: !interrupted, interrupted, local: false, text: None });
    }
}
