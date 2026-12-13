//! The harness's invariants: what each effect may do given the model CLI's state, and what must hold after every step.

use std::collections::BTreeSet;

use super::{Harness, Op, Wire, Written, images_of};
use crate::backend::chat::{PromptId, ReturnedPrompt};
use crate::machines::queue::{QueueEffect, STOP_NAMES, Stage};

impl Harness {
    pub(super) fn effect(&mut self, effect: QueueEffect) {
        match effect {
            QueueEffect::Write { prompt, text, images, behind } => {
                assert!(!self.awaiting_end(), "{prompt:?} written between Agy's interrupt and its TurnEnded");
                self.cancel_sent = false;
                assert!(self.ever_written.insert(prompt.clone()), "{prompt:?} written twice");
                assert!(!self.returned.contains(&prompt), "{prompt:?} written after it was returned");
                assert!(self.submitted.iter().any(|(id, t)| id == &prompt && t == &text), "{prompt:?} written with the wrong text");
                assert_eq!(images, images_of(&prompt, &text), "{prompt:?} written with the wrong images");
                assert_eq!(behind, self.cli_busy(), "{prompt:?} written with behind={behind} against the CLI's state");
                assert!(!behind || self.steers, "{prompt:?} written behind to a CLI that takes nothing mid-turn");
                if !behind {
                    self.turn.clear();
                    self.turn_open = true;
                }
                self.written.push(Written { id: prompt, wire: Wire::Sent, behind });
            }
            QueueEffect::Interrupt { for_prompts } => {
                assert!(!self.awaiting_end(), "a second interrupt before the Agy turn ended");
                assert!(self.cli_turn_active() || self.detached, "an interrupt with no turn or detached work running");
                assert!(for_prompts.len() <= STOP_NAMES, "an interrupt names {} prompts", for_prompts.len());
                let newest = if self.cli_turn_active() { &self.turn[self.turn.len().saturating_sub(STOP_NAMES)..] } else { &[] };
                assert_eq!(for_prompts, newest, "an interrupt names prompts outside the running turn");
                let waiting = |id: &PromptId| self.written.iter().any(|w| &w.id == id && w.behind && w.wire != Wire::Started);
                assert!(!for_prompts.iter().any(waiting), "an interrupt names a prompt still waiting");
                self.interrupted();
            }
            QueueEffect::SendNow => {
                assert!(!self.agy, "Send now to Agy");
                assert!(self.written.iter().any(|w| w.wire == Wire::Queued), "Send now with nothing queued");
                let behind = self.written.iter().any(|w| w.wire == Wire::Queued && w.behind);
                assert!(self.user_send_now || behind, "an armed Send now fired for a prompt that starts its own turn");
            }
            QueueEffect::Withdraw { prompt } => {
                assert!(!self.agy, "a withdraw to Agy");
                let queued = self.written.iter().any(|w| w.id == prompt && w.wire == Wire::Queued && w.behind);
                assert!(queued, "{prompt:?} withdrawn while not waiting in the CLI's queue");
            }
            QueueEffect::ReturnToComposer { prompts, returned } => {
                assert_eq!(prompts.len(), returned.len());
                let mut last = None;
                for (id, ReturnedPrompt { text, images }) in prompts.iter().zip(&returned) {
                    let at = self.submitted.iter().position(|(s, _)| s == id).unwrap_or_else(|| panic!("{id:?} never submitted"));
                    assert!(last < Some(at), "returned out of submission order: {prompts:?}");
                    last = Some(at);
                    assert_eq!(text, &self.submitted[at].1);
                    assert_eq!(images, &images_of(id, text), "{id:?} returned without its images");
                    assert!(!self.consumed.contains(id), "{id:?} returned though the CLI took it");
                    assert!(!self.returned.contains(id), "{id:?} returned twice");
                    assert!(!self.written.iter().any(|w| &w.id == id), "{id:?} returned while the CLI still holds it");
                    self.returned.push(id.clone());
                }
                let mut parts: Vec<&str> = returned.iter().map(|r| r.text.as_str()).filter(|t| !t.trim().is_empty()).collect();
                if !parts.is_empty() {
                    if !self.draft.trim().is_empty() {
                        parts.push(&self.draft);
                    }
                    self.draft = parts.join("\n\n");
                }
            }
        }
    }

    pub(super) fn check(&self, op: &Op) {
        assert_eq!(self.q.draft(), self.draft, "the draft after {op:?}");
        let held: Vec<&PromptId> = self.q.prompts().iter().map(|p| &p.id).collect();
        assert_eq!(held.iter().collect::<BTreeSet<_>>().len(), held.len(), "a prompt held twice: {held:?}");
        for (id, _) in &self.submitted {
            let alive = held.contains(&id) || self.consumed.contains(id);
            assert!(self.returned.contains(id) != alive, "{id:?} lost or both returned and taken after {op:?}");
        }
        if matches!(op, Op::Close | Op::Quit | Op::CliExit) {
            assert!(self.q.prompts().is_empty(), "prompts pending after {op:?}");
        }
        assert_eq!(self.q.cancelling(), self.awaiting_end(), "Agy's cancel state after {op:?}");
        let held = self.q.prompts().iter().filter(|p| p.stage == Stage::Held).count();
        assert!(self.cli_busy() || held == 0, "{held} prompts held while the CLI is idle after {op:?}");
    }
}
