//! A fake driver's worker: its start, its input loop, held points and the inputs a parked turn takes. The turns
//! themselves are in `turn`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use ccm_domain::backend::chat::{Activity, Applied, ChatEvent, PromptId, PromptStage, RunState};
use ccm_domain::backend::request::{RequestAnswer, RequestCard};
use ccm_domain::{Provider, SessionId};

use super::{Emitter, Msg};
use crate::driver::{DriverInput, DriverSpec};
use crate::fake::data::LIVE_CLOCK_MS;
use crate::fake::disk::Disk;
use crate::fake::hooks::{FakeHooks, IDLE};
use crate::fake::script::{DriverScript, Reply};

/// Why a turn stops before its reply played out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stop {
    /// Interrupt, or Send now with prompts waiting.
    User,
    /// The driver was closed or its input channel is gone.
    Gone,
}

/// What connects a worker to its driver, the tests and the disk.
pub(super) struct Wires {
    pub(super) emitter: Arc<Emitter>,
    pub(super) hooks: FakeHooks,
    pub(super) disk: Disk,
    pub(super) rx: Receiver<Msg>,
    /// The backend's clock, read for the activity rows.
    pub(super) clock: Option<Arc<AtomicI64>>,
}

pub(super) struct Player {
    pub(super) session: SessionId,
    /// The session the CLI writes and names: `session`, or the id an Agy that rekeys minted for a fresh one.
    pub(super) file: SessionId,
    pub(super) provider: Provider,
    pub(super) script: DriverScript,
    pub(super) replies: Arc<Mutex<VecDeque<Reply>>>,
    pub(super) emitter: Arc<Emitter>,
    hooks: FakeHooks,
    pub(super) disk: Disk,
    rx: Receiver<Msg>,
    backend_clock: Option<Arc<AtomicI64>>,
    /// Model, effort, mode.
    pub(super) settings: Applied,
    /// This host's number among the factory's starts, so a restarted session never reuses a line or message id.
    pub(super) host: usize,
    lines: u64,
    pub(super) messages: u64,
    clock: i64,
    /// Inputs that arrived while no turn could take them (before live, during detached work), run afterwards.
    pub(super) early: Vec<DriverInput>,
    /// Claude's prompts waiting behind the running turn.
    pub(super) queued: Vec<(PromptId, String)>,
    /// Agy steers not yet on the file: their user steps land before the turn's next block.
    pub(super) steers: Vec<(PromptId, String)>,
    /// The prompts the running turn answers.
    pub(super) turn: Vec<PromptId>,
    pub(super) running: bool,
    /// The streaming API message and its next block index.
    pub(super) message: Option<(String, u32)>,
    /// The block streaming now (begun, not stopped).
    pub(super) open: Option<(String, u32)>,
    /// Blocks begun this turn (for `stream-<k>`), and whether a message streamed yet.
    pub(super) blocks: u32,
    pub(super) streamed: bool,
    /// The turn's settled text.
    pub(super) text: String,
    /// The open card the turn is parked on.
    pub(super) card: Option<String>,
    pub(super) stop: Option<Stop>,
}

impl Player {
    pub(super) fn new(host: usize, spec: &DriverSpec, script: DriverScript, replies: Arc<Mutex<VecDeque<Reply>>>, wires: Wires) -> Player {
        let Wires { emitter, hooks, disk, rx, clock } = wires;
        let Applied { model, effort, mode, ultracode } = script.settings.clone();
        let settings = Applied {
            model: spec.model.clone().or(model),
            effort: spec.effort.clone().or(effort),
            mode: spec.mode.clone().or(mode),
            ultracode: ultracode.map(|on| on || spec.ultracode),
        };
        // agy names only a conversation it starts afresh: one with nothing on disk yet.
        let fresh = script.rekeys && disk.turns(&spec.session).is_empty();
        Player {
            file: if fresh { super::start::minted(&spec.session) } else { spec.session.clone() },
            session: spec.session.clone(),
            provider: script.provider,
            script,
            replies,
            host,
            emitter,
            hooks,
            disk,
            rx,
            backend_clock: clock,
            settings,
            lines: 0,
            messages: 0,
            clock: LIVE_CLOCK_MS,
            early: Vec::new(),
            queued: Vec::new(),
            steers: Vec::new(),
            turn: Vec::new(),
            running: false,
            message: None,
            open: None,
            blocks: 0,
            streamed: false,
            text: String::new(),
            card: None,
            stop: None,
        }
    }

    /// The worker's whole life: start, then each input in order until the driver ends.
    pub(super) fn run(mut self) {
        if self.start() {
            self.drain_early();
            while !self.emitter.is_gone() {
                self.hooks.set_parked(&self.session, &self.emitter, Some(IDLE));
                match self.rx.recv() {
                    Ok(Msg::Input(input)) => {
                        self.hooks.taken(&self.session, &self.emitter);
                        self.idle(*input);
                    }
                    Ok(Msg::Wake) => {}
                    Err(_) => break,
                }
            }
        }
        self.hooks.exited(&self.session, &self.emitter);
    }

    /// Handles an input with no turn running.
    fn idle(&mut self, input: DriverInput) {
        match input {
            DriverInput::Prompt { prompt, text, .. } => self.run_turns(vec![(prompt, text)]),
            DriverInput::Withdraw { prompt } => self.withdraw(prompt),
            // The turn its card belonged to ended before the answer was read.
            DriverInput::Answer { card, answer } => self.answer(&card.id, &answer),
            DriverInput::Interrupt { .. } | DriverInput::SendNow => {}
            other => self.setting(other),
        }
    }

    /// Handles an input that arrived while the turn is parked (a held point, an open card).
    fn parked(&mut self, input: DriverInput) {
        if !self.running {
            return match (&input, self.emitter.status(|s| s.live)) {
                // Both CLIs cancel the prompts they hold for a session not open yet.
                (DriverInput::Interrupt { .. }, false) => self.cancel_early(),
                // A Stop during detached work ends it.
                (DriverInput::Interrupt { .. }, true) => self.stop = Some(Stop::User),
                _ => self.early.push(input),
            };
        }
        match input {
            DriverInput::Prompt { prompt, text, .. } => match self.provider {
                Provider::Claude => {
                    self.stage(&prompt, PromptStage::Queued);
                    self.queued.push((prompt, text));
                }
                Provider::Agy => {
                    self.stage(&prompt, PromptStage::Steered);
                    self.steers.push((prompt.clone(), text));
                    self.turn.push(prompt);
                }
            },
            // Claude spares a turn that holds none of the prompts a Stop names.
            DriverInput::Interrupt { for_prompts }
                if self.provider == Provider::Claude && !for_prompts.is_empty() && !for_prompts.iter().any(|p| self.turn.contains(p)) => {}
            DriverInput::Interrupt { .. } => self.stop = Some(Stop::User),
            DriverInput::SendNow if !self.queued.is_empty() => self.stop = Some(Stop::User),
            DriverInput::SendNow => {}
            DriverInput::Withdraw { prompt } => self.withdraw(prompt),
            DriverInput::Answer { card, answer } => self.answer(&card.id, &answer),
            other => self.setting(other),
        }
    }

    fn cancel_early(&mut self) {
        for input in std::mem::take(&mut self.early) {
            match input {
                DriverInput::Prompt { prompt, .. } => self.stage(&prompt, PromptStage::Cancelled),
                other => self.early.push(other),
            }
        }
    }

    pub(super) fn drain_early(&mut self) {
        for input in std::mem::take(&mut self.early) {
            if self.emitter.is_gone() {
                return;
            }
            self.idle(input);
        }
    }

    fn answer(&mut self, card: &str, answer: &RequestAnswer) {
        if self.card.as_deref() != Some(card) {
            let error = Some(format!("no open request {card}"));
            return self.emit(ChatEvent::RequestSettled { request: card.to_owned(), ok: false, error });
        }
        self.close_card();
        self.emit(ChatEvent::RequestSettled { request: card.to_owned(), ok: true, error: None });
        self.emit(ChatEvent::Run { run: RunState::Running });
        if let RequestAnswer::Dismiss { interrupt: true, .. } = answer {
            self.stop = Some(Stop::User);
        }
    }

    /// The open card leaves the turn; its id while no answer took it (that answer settles it instead, read or not).
    pub(super) fn close_card(&mut self) -> Option<String> {
        let card = self.card.take()?;
        let answered = self.emitter.status(|s| {
            s.cards.retain(|c| c.id != card);
            let answered = s.answered.contains(&card);
            s.answered.retain(|a| *a != card);
            answered
        });
        (!answered).then_some(card)
    }

    pub(super) fn open_card(&mut self, card: &RequestCard) {
        self.emitter.status(|s| s.cards.push(card.clone()));
        self.card = Some(card.id.clone());
    }

    fn withdraw(&mut self, prompt: PromptId) {
        match self.queued.iter().position(|(p, _)| *p == prompt) {
            Some(at) => {
                self.queued.remove(at);
                self.stage(&prompt, PromptStage::Cancelled);
            }
            None => self.emit(ChatEvent::Refused { what: "withdraw".into(), reason: "Claude had already taken the prompt".into() }),
        }
    }

    fn setting(&mut self, input: DriverInput) {
        match input {
            DriverInput::SetModel { model } => self.settings.model = model,
            // As Claude does, an effort that moves the level turns ultracode off.
            DriverInput::SetEffort { effort } => {
                if effort != self.settings.effort && self.settings.ultracode.is_some() {
                    self.settings.ultracode = Some(false);
                }
                self.settings.effort = effort;
            }
            DriverInput::SetMode { mode } => self.settings.mode = Some(mode),
            DriverInput::SetUltracode { on } => self.settings.ultracode = self.settings.ultracode.map(|_| on),
            _ => return,
        }
        let settings = self.settings_event();
        self.emit(settings);
    }

    pub(super) fn settings_event(&self) -> ChatEvent {
        ChatEvent::Settings(self.settings.clone())
    }

    /// Stops at `point` while it is held, taking inputs meanwhile; false once the turn must stop.
    pub(super) fn point(&mut self, point: &str) -> bool {
        while !self.halted() && self.hooks.park_if_held(&self.session, &self.emitter, point) {
            self.next_msg();
        }
        !self.halted()
    }

    /// Parks at an open card until it leaves or the turn stops.
    pub(super) fn wait_card(&mut self, point: &str) -> bool {
        while self.card.is_some() && !self.halted() {
            self.hooks.set_parked(&self.session, &self.emitter, Some(point));
            self.next_msg();
        }
        !self.halted()
    }

    fn next_msg(&mut self) {
        match self.rx.recv() {
            Ok(Msg::Input(input)) => {
                self.hooks.taken(&self.session, &self.emitter);
                self.parked(*input);
            }
            Ok(Msg::Wake) => {}
            Err(_) => self.stop = Some(Stop::Gone),
        }
    }

    pub(super) fn halted(&self) -> bool {
        self.stop.is_some() || self.emitter.is_gone()
    }

    pub(super) fn emit(&self, event: ChatEvent) {
        self.emitter.emit(event);
    }

    pub(super) fn stage(&self, prompt: &PromptId, stage: PromptStage) {
        self.emit(ChatEvent::Prompt { prompt: prompt.clone(), stage });
    }

    pub(super) fn activity(&mut self, label: Option<&str>) {
        let since_ms = label.map(|_| self.now());
        self.emit(ChatEvent::Activity { activity: Activity { label: label.map(str::to_owned), since_ms, ..Activity::default() } });
    }

    /// What the activity rows stamp: the backend's clock, else this driver's own.
    pub(super) fn now(&mut self) -> i64 {
        match &self.backend_clock {
            Some(clock) => clock.load(Ordering::SeqCst),
            None => self.tick(),
        }
    }

    pub(super) fn set_running(&mut self, running: bool) {
        self.running = running;
        self.emitter.status(|s| s.running = running);
    }

    /// A new file line's uuid: the session's first eight characters, the host's number and its own counter.
    pub(super) fn line(&mut self) -> String {
        self.lines += 1;
        let head: String = self.session.as_str().chars().chain(std::iter::repeat('0')).take(8).collect();
        format!("{head}-d15c-4{:03x}-9000-{:012x}", self.host % 0x1000, self.lines)
    }

    /// The fake clock, a second per reading.
    pub(super) fn tick(&mut self) -> i64 {
        self.clock += 1000;
        self.clock
    }
}
