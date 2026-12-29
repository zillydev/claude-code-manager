//! The queue's one transition function.

use super::compose::{Direction, Recall, recall_step, return_to_box};
use super::{Capabilities, Pending, Placement, QueueEffect, QueueInput, STOP_NAMES, Stage, WAITING_TASKS};
use crate::backend::chat::{ChatEvent, ImageAttachment, PromptId, PromptStage, ReturnedPrompt, RunState, SendMode, returned_texts};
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
    /// A cancel awaits the stopped turn's end (Agy's prompt RPC reply, an Interrupt's stop), so nothing is written.
    cancelling: bool,
    /// Agy works with no prompt RPC open (`ChatEvent::Detached`): a Stop still reaches it.
    detached: bool,
    /// The prompts of the turn on screen, newest last, for the names a Stop sends.
    turn: Vec<PromptId>,
    /// `turn`'s turn ended and no later one has been seen to start.
    turn_ended: bool,
    /// A card blocks the active turn (`RunState::RequiresAction`), so queued prompts wait for the user's answer.
    requires_action: bool,
    /// Agy's prompt RPC is open only for background tasks (`WAITING_TASKS`), ready to drain one queued prompt.
    waiting_tasks: bool,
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
            requires_action: false,
            waiting_tasks: false,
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

    /// A cancel settles: nothing is written until the stopped turn ends.
    pub fn cancelling(&self) -> bool {
        self.cancelling
    }

    /// What `p` does mid-turn now: a steer the CLI cannot take waits as a queued prompt.
    pub fn mode(&self, p: &Pending) -> SendMode {
        if p.mode == SendMode::Steer && !self.caps.steers && !p.behind { SendMode::Queue } else { p.mode }
    }

    /// How a window draws `p`; none for one on its way back to the box.
    pub fn shown(&self, p: &Pending) -> Option<PromptStage> {
        let mode = self.mode(p);
        Some(match p.stage {
            Stage::Held if mode == SendMode::Queue => PromptStage::Queued,
            Stage::Held => PromptStage::Sending,
            Stage::Sending | Stage::Queued if p.behind && mode == SendMode::Steer => PromptStage::Steering,
            Stage::Sending => PromptStage::Sending,
            Stage::Queued => PromptStage::Queued,
            Stage::Taken if p.steered => PromptStage::Steered,
            Stage::Taken => PromptStage::Started,
            Stage::Returning => return None,
        })
    }

    /// The prompts ↑ in an empty composer takes back, oldest first: the queued ones still the client's or on the CLI's
    /// queue and not already being withdrawn. A steer or an Interrupt's prompt is never given back on request.
    pub fn withdrawable(&self) -> Vec<PromptId> {
        self.prompts.iter().filter(|p| self.can_withdraw(p)).map(|p| p.id.clone()).collect()
    }

    /// How many prompts are still to run as a turn of their own: held, on the CLI's queue, or written as the next turn
    /// and not started while no turn has ended since. A steer joins the running turn, so it is none.
    pub fn waiting_turns(&self) -> usize {
        let own = |p: &&Pending| match p.stage {
            Stage::Taken | Stage::Returning => false,
            Stage::Held => true,
            _ if p.behind => self.mode(p) != SendMode::Steer,
            Stage::Sending | Stage::Queued => !self.turn_ended,
        };
        self.prompts.iter().filter(own).count()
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
            QueueInput::Submit { prompt, text, images, mode } => self.submit(prompt, text, images, mode, &mut out),
            QueueInput::SendNow => self.send_now(&mut out),
            QueueInput::Withdraw { prompt } => self.withdraw(&prompt, &mut out),
            QueueInput::Stop => self.stop(false, &mut out),
            QueueInput::EditDraft { text } => self.draft = text,
            QueueInput::Close | QueueInput::Quit => self.end_host(&mut out),
            QueueInput::Event(event) => self.event(event, now_ms, &mut out),
        }
        self.hand_back(&mut out);
        // A cancel ends with the stopped turn; with no turn running nor a prompt on its way (a Stop before Agy's session
        // opened, on a detached card) nothing will end, and the next prompt must not wait for it.
        if !self.running && !self.prompts.iter().any(|p| matches!(p.stage, Stage::Sending | Stage::Queued)) {
            self.cancelling = false;
        }
        self.flush(now_ms, &mut out);
        self.announce(&mut out);
        out
    }

    fn submit(&mut self, id: PromptId, text: String, images: Vec<ImageAttachment>, mode: SendMode, out: &mut Vec<QueueEffect>) {
        self.draft.clear();
        self.recall = None;
        let pending = Pending {
            id,
            text,
            images,
            stage: Stage::Held,
            mode,
            behind: false,
            taken_ms: None,
            steered: false,
            settling: false,
            unanswered: false,
            withdrawing: false,
            announced: false,
        };
        self.prompts.push(pending);
        if mode == SendMode::Interrupt && self.turn_active() {
            self.stop(true, out);
        }
    }

    fn event(&mut self, event: ChatEvent, now_ms: u64, out: &mut Vec<QueueEffect>) {
        match event {
            ChatEvent::Info { info } => self.caps = Capabilities::of(&info),
            ChatEvent::Run { run: RunState::Idle } => {
                self.running = false;
                self.requires_action = false;
                self.waiting_tasks = false;
                self.turn.clear();
                self.turn_ended = false;
                // Idle means no turn: nothing taken can be put back any more, and nothing it let go is still to be named,
                // but for what a Stop has reached since, whose fate a late Idle does not say.
                self.prompts.retain(|p| p.stage != Stage::Taken);
                if !self.cancelling {
                    self.prompts.iter_mut().for_each(|p| p.settling = false);
                }
            }
            // Detached work asking a question runs with no prompt RPC, so a queued send still starts a new turn.
            ChatEvent::Run { run: RunState::RequiresAction } if self.detached && !self.running => {}
            ChatEvent::Run { run } => {
                self.running = true;
                self.requires_action = run == RunState::RequiresAction;
                if self.requires_action {
                    self.waiting_tasks = false;
                }
            }
            ChatEvent::Activity { activity } => {
                self.waiting_tasks = activity.label.as_deref() == Some(WAITING_TASKS);
            }
            ChatEvent::Prompt { prompt, stage } => self.stage(&prompt, stage, now_ms),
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
                self.requires_action = false;
                self.waiting_tasks = false;
                self.turn_ended = true;
                self.cancelling = false;
                // Agy's prompt RPC replies with the turn's end, even when nothing said its prompt started. Claude always reports
                // `Started`, and a turn of its own (a background task's) ends with the next prompt still waiting.
                if self.caps.provider == Provider::Agy {
                    for p in self.prompts.iter_mut().filter(|p| starts_turn(p)) {
                        p.stage = Stage::Taken;
                    }
                }
                // Agy's and Codex's drivers say `Steering` as they send a steer into a running turn, so one still unheard came
                // after the turn's end, as did one Codex left unanswered: it starts the next turn, ahead of what is queued.
                if !self.caps.requeues_steers {
                    self.settle();
                    if let Some(crossed) = self.prompts.iter_mut().find(|p| is_steer(p) && p.stage == Stage::Sending) {
                        crossed.behind = false;
                        self.turn.clear();
                        self.turn_ended = false;
                    }
                }
            }
            ChatEvent::Detached { active } => self.detached = active,
            ChatEvent::Exit { .. } => self.end_host(out),
            _ => {}
        }
    }

    fn stage(&mut self, id: &PromptId, stage: PromptStage, now_ms: u64) {
        // The CLI can only speak of a prompt it was given; a held one has not been.
        let Some(at) = self.prompts.iter().position(|p| &p.id == id && p.stage != Stage::Held) else { return };
        let unanswered = std::mem::take(&mut self.prompts[at].unanswered);
        match stage {
            // Codex's driver takes back `Steering` as a turn ends whose CLI has not answered the steer: it crossed the end.
            PromptStage::Sending => {
                let p = &mut self.prompts[at];
                if p.stage == Stage::Queued && p.behind && p.mode == SendMode::Steer {
                    p.stage = Stage::Sending;
                    p.unanswered = true;
                }
            }
            // A steer is the turn's for good: a `Queued` heard after it (a host's late word) never puts it back.
            PromptStage::Queued | PromptStage::Steering if self.prompts[at].steered => {}
            PromptStage::Queued | PromptStage::Steering => {
                let p = &mut self.prompts[at];
                if p.stage == Stage::Taken {
                    // A put-back (Claude requeues only prompts written behind): waiting again, no longer one of the turn's.
                    p.taken_ms = None;
                    self.turn.retain(|t| t != id);
                }
                p.stage = Stage::Queued;
                if stage == PromptStage::Steering {
                    self.waiting_tasks = false;
                    // One that crossed a turn's end joined the turn Codex drained from its own queue instead of starting one.
                    p.behind |= self.running;
                }
                // Codex refused the steer for its turn (a review, a compaction) and queued it instead.
                // One that crossed a turn's end, so was never taken as it was sent, can meet another turn and wait behind it.
                let requeued = p.behind || unanswered || (self.running && p.taken_ms.is_none());
                if stage == PromptStage::Queued && requeued && p.mode == SendMode::Steer {
                    p.mode = SendMode::Queue;
                    p.behind = true;
                }
            }
            PromptStage::Started | PromptStage::Steered => {
                let p = &mut self.prompts[at];
                p.stage = Stage::Taken;
                p.steered |= stage == PromptStage::Steered;
                p.withdrawing = false;
                p.taken_ms.get_or_insert(now_ms);
                self.running = true;
                self.waiting_tasks = false;
                self.join_turn(std::slice::from_ref(id));
            }
            PromptStage::Completed => {
                self.prompts.remove(at);
            }
            PromptStage::Cancelled if self.prompts[at].stage == Stage::Taken => {
                self.prompts.remove(at);
            }
            // Cancelled before it ever started (a withdraw, a steer a stop dropped): the user gets it back.
            PromptStage::Cancelled => self.prompts[at].stage = Stage::Returning,
        }
    }

    /// The oldest queued prompt runs next: the client's own goes as an Interrupt would, and Codex's queue starts once
    /// the stopped turn ends.
    fn send_now(&mut self, out: &mut Vec<QueueEffect>) {
        let Some(at) = self.prompts.iter().position(|p| self.can_withdraw(p)) else { return };
        if self.prompts[at].stage != Stage::Held {
            return self.stop(false, out);
        }
        self.prompts[at].mode = SendMode::Interrupt;
        if self.turn_active() {
            self.stop(true, out);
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

    /// A steer written into the running turn that the CLI holds unread.
    fn unread_steer(&self, p: &Pending) -> bool {
        p.behind && self.mode(p) == SendMode::Steer && matches!(p.stage, Stage::Sending | Stage::Queued)
    }

    fn can_withdraw(&self, p: &Pending) -> bool {
        let queued = self.mode(p) == SendMode::Queue;
        match p.stage {
            Stage::Held => queued,
            // On the CLI's queue; one sent idle is its next turn, not a queue row to take back.
            Stage::Queued => queued && p.behind && !p.withdrawing,
            Stage::Sending | Stage::Taken | Stage::Returning => false,
        }
    }

    /// Interrupts the running turn; `urgent` for an Interrupt's prompt, which runs before anything else is written.
    fn stop(&mut self, urgent: bool, out: &mut Vec<QueueEffect>) {
        if self.cancelling {
            return;
        }
        if !self.turn_active() {
            // Agy's background work outlived its turn: `session/cancel` stops it, and no prompt RPC will reply to it.
            if self.detached {
                out.push(QueueEffect::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
            }
            return;
        }
        let from = self.turn.len().saturating_sub(STOP_NAMES);
        // A steer Claude took into the turn goes back on its queue if the stop lands before the model read it, and would
        // then run ahead of what the stop made way for.
        let put_back = |p: &Pending| self.caps.requeues_steers && p.stage == Stage::Taken;
        let cancel_steers = self.prompts.iter().any(|p| self.unread_steer(p) || (is_steer(p) && put_back(p)));
        // Any stop while an Interrupt's prompt is held makes way for it: Codex's queue stays paused and nothing is written
        // until the stopped turn ends.
        let urgent = urgent || self.prompts.iter().any(|p| p.stage == Stage::Held && p.mode == SendMode::Interrupt);
        out.push(QueueEffect::Interrupt { for_prompts: self.turn[from..].to_vec(), cancel_steers, hold_queue: urgent });
        // Agy's `wait-for-prompt`: the turn is over only when its prompt RPC replies. Codex's driver only lets go of a steer
        // left unanswered, whose turn's end would never come; one sent since starts a turn.
        let ends = self.running || self.prompts.iter().any(|p| !p.unanswered && (starts_turn(p) || self.unread_steer(p)));
        self.cancelling = (urgent && ends) || self.caps.settles_stop;
        self.settle();
    }

    /// A Stop or a turn's end reached every prompt the CLI was given: it says next which it lets go of.
    fn settle(&mut self) {
        self.prompts.iter_mut().for_each(|p| p.settling = p.stage != Stage::Held);
    }

    /// A CLI names what it lets go of prompt by prompt, and each hand-back goes on top of the box: what is let go
    /// together waits for the last of it, to go back as one in send order.
    fn hand_back(&mut self, out: &mut Vec<QueueEffect>) {
        let owed = |p: &Pending| match p.stage {
            Stage::Sending => p.settling || p.unanswered,
            Stage::Queued | Stage::Taken => p.settling && is_steer(p),
            Stage::Held | Stage::Returning => false,
        };
        if self.prompts.iter().any(owed) {
            return;
        }
        let (returning, rest) = std::mem::take(&mut self.prompts).into_iter().partition(|p| p.stage == Stage::Returning);
        self.prompts = rest;
        self.give_back(returning, out);
    }

    /// Writes held prompts as far as the CLI can take them now: an Interrupt's first, as soon as the stopped turn ended
    /// and ahead of the CLI's own queue, and nothing else while one waits; then the rest oldest first. A steer passes queued prompts; queued prompts keep
    /// their order, each a turn of its own.
    fn flush(&mut self, now_ms: u64, out: &mut Vec<QueueEffect>) {
        let urgent = |p: &Pending| p.mode == SendMode::Interrupt;
        let order: Vec<usize> = (0..self.prompts.len())
            .filter(|&at| urgent(&self.prompts[at]))
            .chain((0..self.prompts.len()).filter(|&at| !urgent(&self.prompts[at])))
            .collect();
        for at in order {
            if self.prompts[at].stage != Stage::Held || self.cancelling {
                continue;
            }
            // Nothing passes an Interrupt's prompt still held: it runs next.
            let first = (0..self.prompts.len()).find(|&o| self.prompts[o].stage == Stage::Held && urgent(&self.prompts[o]));
            if first.is_some_and(|o| o != at) && !urgent(&self.prompts[at]) {
                continue;
            }
            // Once nothing runs, a steer sent into Agy's or Codex's ended turn and unread counts as dropped with it; Claude runs
            // its next.
            let dropped = |p: &Pending| !self.running && !self.caps.requeues_steers && p.stage == Stage::Queued && self.unread_steer(p);
            let busy = self.running || self.prompts.iter().any(|p| matches!(p.stage, Stage::Sending | Stage::Queued) && !dropped(p));
            // An Interrupt's prompt waits only for the stopped turn and for steers the CLI still holds, which would run
            // ahead of it; never for the CLI's own queue, which stays paused.
            let clear = !self.running && !self.prompts.iter().any(|p| starts_turn(p) || (self.unread_steer(p) && !dropped(p)));
            let drain_wait = self.waiting_tasks
                && self.running
                && !self.requires_action
                && self.caps.provider == Provider::Agy
                && self.caps.steers
                && !self.prompts.iter().any(|p| matches!(p.stage, Stage::Sending | Stage::Queued));
            let place = match self.mode(&self.prompts[at]) {
                _ if !busy => Placement::Turn,
                // A steer needs a turn to join; with none running or on its way it waits in the client for one to start.
                SendMode::Steer if self.turn_active() => Placement::Steer,
                // Agy holds its prompt RPC open while waiting on background tasks: drain the oldest queued prompt into it.
                SendMode::Queue if drain_wait => Placement::Steer,
                SendMode::Queue if self.caps.queues => Placement::Queue,
                SendMode::Interrupt if clear => Placement::Turn,
                SendMode::Queue | SendMode::Steer | SendMode::Interrupt => continue,
            };
            let more = (0..self.prompts.len()).any(|o| o != at && self.prompts[o].stage == Stage::Held && urgent(&self.prompts[o]));
            let place = if place == Placement::Turn && urgent(&self.prompts[at]) && more { Placement::Ahead } else { place };
            if place == Placement::Steer {
                self.waiting_tasks = false;
            }
            let p = &mut self.prompts[at];
            if place == Placement::Steer && p.mode == SendMode::Queue {
                p.mode = SendMode::Steer;
            }
            p.stage = Stage::Sending;
            p.behind = !place.starts_turn();
            if place.starts_turn() {
                // This prompt is the next turn, taken as it is sent. Until it starts, a Stop is a bare interrupt: naming it
                // would spare a turn the CLI runs of its own meanwhile.
                p.taken_ms = Some(now_ms);
                self.turn.clear();
                self.turn_ended = false;
            }
            out.push(QueueEffect::Write { prompt: p.id.clone(), text: p.text.clone(), images: p.images.clone(), place });
        }
    }

    /// Tells the windows what a prompt the client holds waits as, which no CLI says: `Queued` once, and `Sending` once
    /// Send now chose it to run next.
    fn announce(&mut self, out: &mut Vec<QueueEffect>) {
        for at in 0..self.prompts.len() {
            let p = &self.prompts[at];
            let queued = self.mode(p) == SendMode::Queue;
            if p.stage != Stage::Held || p.announced == queued {
                continue;
            }
            let stage = if queued { PromptStage::Queued } else { PromptStage::Sending };
            out.push(QueueEffect::Announce { prompt: p.id.clone(), stage });
            self.prompts[at].announced = queued;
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
        self.requires_action = false;
        self.waiting_tasks = false;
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
}

/// Written to join the running turn.
fn is_steer(p: &Pending) -> bool {
    p.behind && p.mode == SendMode::Steer
}

/// A prompt written as the next turn's start that the CLI has not yet taken.
fn starts_turn(p: &Pending) -> bool {
    !p.behind && matches!(p.stage, Stage::Sending | Stage::Queued)
}
