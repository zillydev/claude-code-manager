//! The harness's invariants: what each effect may do given the model CLI's state, and what must hold after every step.

use std::collections::BTreeSet;

use super::{Harness, Op, Wire, Written, images_of};
use crate::backend::chat::{PromptId, PromptStage, ReturnedPrompt, SendMode};
use crate::machines::queue::{Placement, QueueEffect, STOP_NAMES, Stage};

impl Harness {
    pub(super) fn effect(&mut self, effect: QueueEffect) {
        match effect {
            QueueEffect::Write { prompt, text, images, place } => {
                assert!(!self.awaiting_end(), "{prompt:?} written while a cancel settles");
                self.cancel_sent = false;
                assert!(self.ever_written.insert(prompt.clone()), "{prompt:?} written twice");
                assert!(!self.returned.contains(&prompt), "{prompt:?} written after it was returned");
                assert!(self.submitted.iter().any(|(id, t)| id == &prompt && t == &text), "{prompt:?} written with the wrong text");
                assert_eq!(images, images_of(&prompt, &text), "{prompt:?} written with the wrong images");
                let mode = self.modes[&prompt];
                let urgent = self.urgent(&prompt);
                let urgent_after = self.q.prompts().iter().any(|p| p.id != prompt && p.stage == Stage::Held && self.urgent(&p.id));
                match place {
                    // An Interrupt's prompt goes ahead of Codex's paused queue, but never of a steer the CLI holds unread;
                    // any other waits for everything in flight.
                    Placement::Turn | Placement::Ahead if urgent => {
                        assert!(!self.turn_running(), "{prompt:?} started a turn over a running one");
                        let unread = self.written.iter().any(|w| w.place == Placement::Steer && w.wire != Wire::Started);
                        assert!(!unread, "{prompt:?} started a turn the CLI's unread steer would run ahead of");
                        assert_eq!(place == Placement::Ahead, urgent_after, "{prompt:?} is Ahead exactly when another Interrupt's follows");
                    }
                    Placement::Ahead => panic!("{prompt:?} ({mode:?}) written Ahead though no Interrupt's prompt"),
                    Placement::Turn => assert!(!self.cli_busy(), "{prompt:?} ({mode:?}) started a turn while the CLI was busy"),
                    Placement::Steer => {
                        assert!((self.cli_busy() || self.unheard_let_go()) && self.steers, "{prompt:?} steered with no turn to take it");
                        assert!(
                            mode == SendMode::Steer || (mode == SendMode::Queue && self.agy() && self.waiting_tasks),
                            "{prompt:?} steered though sent {mode:?}"
                        );
                        self.waiting_tasks = false;
                    }
                    Placement::Queue => {
                        assert!(self.cli_busy() && self.queues, "{prompt:?} queued on a CLI with no queue or nothing running");
                        assert_eq!(mode, SendMode::Queue, "{prompt:?} queued on the CLI though sent {mode:?}");
                    }
                }
                let urgent_held = self.q.prompts().iter().any(|p| p.stage == Stage::Held && self.urgent(&p.id));
                assert!(urgent || !urgent_held || !place.starts_turn(), "{prompt:?} started a turn ahead of an Interrupt's prompt");
                if place.starts_turn() {
                    self.turn.clear();
                    self.turn_open = true;
                }
                // With no turn but an unanswered steer's to come, Codex's driver starts one for a steer sent now, and
                // OpenCode's whenever none runs.
                let late = place == Placement::Steer && (self.only_unanswered() || !self.cli_busy());
                let place = if late { Placement::Turn } else { place };
                self.written.push(Written { id: prompt, wire: Wire::Sent, place, crossed: self.ended, unanswered: false, late });
            }
            QueueEffect::Interrupt { for_prompts, cancel_steers, hold_queue } => {
                assert!(!self.awaiting_end(), "a second interrupt before the cancelled turn ended");
                assert!(self.turn_running() || self.detached, "an interrupt with no turn or detached work running");
                assert!(for_prompts.len() <= STOP_NAMES, "an interrupt names {} prompts", for_prompts.len());
                let newest = if self.turn_running() { &self.turn[self.turn.len().saturating_sub(STOP_NAMES)..] } else { &[] };
                assert_eq!(for_prompts, newest, "an interrupt names prompts outside the running turn");
                let waiting = |id: &PromptId| self.written.iter().any(|w| &w.id == id && w.behind() && w.wire != Wire::Started);
                assert!(!for_prompts.iter().any(waiting), "an interrupt names a prompt still waiting");
                let unread = self.written.iter().any(|w| w.place == Placement::Steer && w.wire != Wire::Started);
                // Claude puts a steer it took back on its queue when the stop lands before the model read it.
                let taken = self.claude() && self.written.iter().any(|w| w.place == Placement::Steer && w.wire == Wire::Started);
                // Codex's and OpenCode's drivers take no notice of it.
                assert!(
                    self.codex() || self.opencode() || cancel_steers == (unread || taken),
                    "cancel_steers against the steers the CLI holds or may put back"
                );
                let held_urgent = self.q.prompts().iter().any(|p| p.stage == Stage::Held && self.urgent(&p.id));
                assert!(!hold_queue || held_urgent, "an interrupt holds the queue with no Interrupt's prompt waiting");
                self.interrupted(cancel_steers, hold_queue);
            }
            QueueEffect::Withdraw { prompt } => {
                let queued = self.written.iter().any(|w| w.id == prompt && w.wire == Wire::Queued && w.place == Placement::Queue);
                assert!(queued, "{prompt:?} withdrawn while not a row on the CLI's queue");
            }
            QueueEffect::Announce { prompt, stage } => {
                let held = self.q.prompts().iter().any(|p| p.id == prompt && p.stage == Stage::Held);
                assert!(held, "{prompt:?} announced {stage:?} though the client does not hold it");
                match stage {
                    PromptStage::Queued => assert!(!self.urgent(&prompt), "{prompt:?} shown queued though it runs next"),
                    PromptStage::Sending => {
                        assert!(self.urgent(&prompt), "{prompt:?} shown sending though it waits queued");
                        let sent = self.modes[&prompt];
                        assert_ne!(sent, SendMode::Interrupt, "{prompt:?} chosen by Send now though not queued");
                        assert!(sent == SendMode::Queue || !self.steers, "{prompt:?} chosen by Send now though a steer");
                    }
                    other => panic!("{prompt:?} announced {other:?}"),
                }
            }
            QueueEffect::ReturnToComposer { prompts, returned } => {
                assert_eq!(prompts.len(), returned.len());
                let with = self.let_go.iter().filter(|id| prompts.contains(id)).count();
                assert!(with == 0 || with == self.let_go.len(), "{:?} let go together, returned apart: {prompts:?}", self.let_go);
                let owed = self.written.iter().any(|w| w.unanswered && w.wire != Wire::Started);
                let let_go = prompts.iter().any(|id| self.ever_written.contains(id));
                assert!(!(owed && let_go), "{prompts:?} returned before Codex answered a steer it may drop too");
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

    /// `id` runs next once the stopped turn ends: an Interrupt's prompt, or the one Send now chose.
    fn urgent(&self, id: &PromptId) -> bool {
        self.q.prompts().iter().any(|p| &p.id == id && p.mode == SendMode::Interrupt)
    }

    /// OpenCode ended a turn without taking the prompt that waited to start one, and the client has yet to hear so.
    fn unheard_let_go(&self) -> bool {
        let waits = |id: &PromptId| self.q.prompts().iter().any(|p| &p.id == id && matches!(p.stage, Stage::Sending | Stage::Queued));
        self.opencode() && self.let_go.iter().any(waits)
    }

    pub(super) fn check(&mut self, op: &Op) {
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
        assert_eq!(self.q.cancelling(), self.awaiting_end(), "the cancel state after {op:?}");
        if !self.awaiting_end() {
            self.cancel_sent = false;
        }
        let withdrawable = self.q.withdrawable();
        for p in self.q.prompts() {
            let mode = self.q.mode(p);
            if withdrawable.contains(&p.id) {
                assert_eq!(mode, SendMode::Queue, "{:?} ({mode:?}) offered back after {op:?}", p.id);
            }
            if p.behind && mode == SendMode::Steer && matches!(p.stage, Stage::Sending | Stage::Queued) {
                assert_eq!(self.q.shown(p), Some(PromptStage::Steering), "{:?} not shown steering after {op:?}", p.id);
            }
        }
        let held = self.q.prompts().iter().filter(|p| p.stage == Stage::Held).count();
        assert!(self.cli_busy() || held == 0, "{held} prompts held while the CLI is idle after {op:?}");
        let returning = self.q.prompts().iter().any(|p| p.stage == Stage::Returning);
        assert!(self.cli_busy() || self.idle_due || !returning, "a dropped prompt is kept from the box while the CLI is idle after {op:?}");
    }
}
