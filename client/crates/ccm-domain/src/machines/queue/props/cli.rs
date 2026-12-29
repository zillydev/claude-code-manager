//! The model CLI's side of a turn: Agy opening its session, a prompt starting, the interrupt, the turn's end.

use super::{Harness, Wire, Written};
use crate::backend::chat::{ChatEvent, PromptStage, RunState};
use crate::machines::queue::Placement;
use crate::session::Provider;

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

    /// The CLI starts the i-th written prompt (every CLI but Claude steers in a steer while its turn runs, though
    /// OpenCode says `Started` of the first of ours in a turn it runs for another client).
    pub(super) fn start(&mut self, i: usize) {
        let (id, place) = (self.written[i].id.clone(), self.written[i].place);
        self.written[i].wire = Wire::Started;
        self.waiting_tasks = false;
        self.consumed.insert(id.clone());
        let first = self.opencode() && (!self.turn_open || self.turn.is_empty());
        let steer = !self.claude() && !first && place == Placement::Steer && self.running;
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
    /// card and work and goes idle; otherwise the open RPC replies later, as OpenCode's turn or inbox does.
    pub(super) fn interrupted(&mut self, cancel_steers: bool, hold_queue: bool) {
        // Codex's driver lets go of the steers the last turn left unanswered, and with no other turn nothing will end.
        let (claude, codex, unopened) = (self.claude(), self.codex(), !self.open);
        let drops = |w: &Written| {
            let steer = w.place == Placement::Steer;
            w.wire != Wire::Started && (unopened || (codex && w.unanswered) || (claude && cancel_steers && steer))
        };
        let mut dropped = Vec::new();
        while let Some(i) = self.pick(0, drops) {
            let id = self.written.remove(i).id;
            self.turn.retain(|t| t != &id);
            self.later.push(ChatEvent::Prompt { prompt: id.clone(), stage: PromptStage::Cancelled });
            dropped.push(id);
        }
        self.let_go = dropped;
        if self.opencode() {
            self.cancel_sent = true;
            return;
        }
        if !self.agy() {
            self.cancel_sent = hold_queue && (!self.codex() || self.turn_running());
            return;
        }
        if unopened {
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

    /// Every CLI but Claude says `Steering` of each steer it took into the running turn, before anything of its end.
    pub(super) fn hear_steering(&mut self) {
        let unheard = |w: &Written| w.place == Placement::Steer && w.wire == Wire::Sent && !w.crossed;
        while !self.claude()
            && let Some(i) = self.pick(0, unheard)
        {
            self.written[i].wire = Wire::Queued;
            self.written[i].unanswered = false;
            self.stage(self.written[i].id.clone(), PromptStage::Steering);
        }
    }

    /// Something runs that can end: OpenCode's prompt that no turn took ends only by a Stop.
    pub(super) fn can_end(&self) -> bool {
        if self.opencode() { self.running || self.awaiting_end() } else { self.turn_running() }
    }

    /// OpenCode lets go of the n-th prompt its turn has not taken; with no turn, of every one: as a Stop's, else newest
    /// first, since each then goes back on top of the box by itself.
    pub(super) fn let_go_untaken(&mut self, n: usize) {
        self.hear_steering();
        let mut dropped = Vec::new();
        while let Some(i) = self.pick(n, |w| w.wire != Wire::Started) {
            dropped.push(self.written.remove(i).id);
            if self.running {
                break;
            }
        }
        dropped.sort_by_key(|id| self.submitted.iter().position(|(s, _)| s == id));
        if self.cancel_sent {
            self.let_go.clone_from(&dropped);
        } else {
            dropped.reverse();
        }
        self.idle_due |= !dropped.is_empty() && !self.cli_busy();
        for id in dropped {
            self.stage(id, PromptStage::Cancelled);
        }
    }

    /// The turn ends: Claude's prompts complete before its `TurnEnded`, the others' settle after it, and what the turn
    /// never took comes back. The oldest steer that crossed the end, or that OpenCode's turn left, starts the next one.
    pub(super) fn end_turn(&mut self, interrupted: bool) {
        self.hear_steering();
        self.ended = true;
        let mut dropped = Vec::new();
        if self.opencode() {
            let stopped = interrupted || self.cancel_sent;
            while let Some(i) = self.pick(0, |w| stopped && w.wire != Wire::Started && !w.crossed) {
                dropped.push(self.written.remove(i).id);
            }
            while let Some(i) = self.pick(0, |w| w.wire != Wire::Started && w.place == Placement::Steer && !w.crossed) {
                self.written[i].crossed = true;
                self.written[i].unanswered = true;
                self.written[i].wire = Wire::Sent;
                self.stage(self.written[i].id.clone(), PromptStage::Sending);
            }
        } else if !self.agy() {
            while let Some(i) = self.pick(0, |w| w.wire != Wire::Started && !w.behind()) {
                self.start(i);
            }
            if self.codex() {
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
        let opencode = self.opencode();
        while let Some(i) = self.pick(0, |w| w.wire == Wire::Started || (!opencode && w.wire == Wire::Sent && !w.behind())) {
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
        self.idle_due = !self.claude() && !(self.opencode() && self.cli_busy());
        self.let_go.clone_from(&dropped);
        self.feed(ChatEvent::TurnEnded { ok: !interrupted, interrupted, local: false, text: None });
        let fate = if self.agy() && interrupted { PromptStage::Cancelled } else { PromptStage::Completed };
        let settled = settled.into_iter().map(|id| (id, fate));
        let dropped = dropped.into_iter().map(|id| (id, PromptStage::Cancelled));
        let fates: Vec<_> = if self.opencode() { dropped.chain(settled).collect() } else { settled.chain(dropped).collect() };
        for (id, fate) in fates {
            self.stage(id, fate);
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

    pub(super) fn claude(&self) -> bool {
        self.cli == Provider::Claude
    }

    pub(super) fn agy(&self) -> bool {
        self.cli == Provider::Agy
    }

    pub(super) fn codex(&self) -> bool {
        self.cli == Provider::Codex
    }

    pub(super) fn opencode(&self) -> bool {
        self.cli == Provider::OpenCode
    }
}
