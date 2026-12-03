//! A fake driver's worker: its start, its input loop, held points and the inputs a parked turn takes. The turns
//! themselves are in `turn`.

use std::collections::VecDeque;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use ccm_domain::backend::chat::{
    Activity, ChatEvent, ChatInfo, HostExit, HostPhase, ModelChoice, PromptId, PromptStage, RunState, SlashCommand, TurnFailure,
};
use ccm_domain::backend::request::{RequestAnswer, RequestCard};
use ccm_domain::{Provider, SessionId};

use super::{Emitter, Msg};
use crate::driver::{DriverInput, DriverSpec};
use crate::fake::data::LIVE_CLOCK_MS;
use crate::fake::disk::Disk;
use crate::fake::hooks::{FakeHooks, IDLE, LIVE};
use crate::fake::script::{DriverScript, Reply, Start};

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
}

pub(super) struct Player {
    pub(super) session: SessionId,
    pub(super) provider: Provider,
    script: DriverScript,
    pub(super) replies: Arc<Mutex<VecDeque<Reply>>>,
    pub(super) emitter: Arc<Emitter>,
    hooks: FakeHooks,
    pub(super) disk: Disk,
    rx: Receiver<Msg>,
    /// Model, effort, mode.
    pub(super) settings: (Option<String>, Option<String>, Option<String>),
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
    pub(super) steers: Vec<String>,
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
        let Wires { emitter, hooks, disk, rx } = wires;
        let (model, effort, mode) = script.settings.clone();
        let settings = (spec.model.clone().or(model), spec.effort.clone().or(effort), spec.mode.clone().or(mode));
        Player {
            session: spec.session.clone(),
            provider: script.provider,
            script,
            replies,
            host,
            emitter,
            hooks,
            disk,
            rx,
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

    fn start(&mut self) -> bool {
        if self.provider == Provider::Agy {
            self.emit(ChatEvent::Phase { phase: HostPhase::Starting });
        }
        if let Start::ExitAtStart { code, stderr_tail } = self.script.start.clone() {
            if self.provider == Provider::Agy {
                let message = stderr_tail.last().cloned().unwrap_or_else(|| "agy could not open the session".to_owned());
                let failure =
                    TurnFailure { kind: "session_start".into(), status: None, message, resets_at: None, action_url: None, prompts: vec![] };
                self.emit(ChatEvent::Failure { failure });
            }
            self.emit(ChatEvent::Exit { exit: HostExit { code, stderr_tail, closed: false, at_start: true, during_turn: false } });
            return false;
        }
        if !self.point(LIVE) {
            return false;
        }
        let info = ChatEvent::Info { info: self.info() };
        let (live, settings) = (ChatEvent::Phase { phase: HostPhase::Live }, self.settings_event());
        let events = match self.provider {
            Provider::Claude => vec![live, info, ChatEvent::Run { run: RunState::Idle }, settings],
            Provider::Agy => vec![info, settings, live],
        };
        events.into_iter().for_each(|e| self.emit(e));
        self.emitter.status(|s| s.live = true);
        true
    }

    fn info(&self) -> ChatInfo {
        let model = |id: &str, label: &str, efforts: &[&str]| ModelChoice {
            id: id.into(),
            label: label.into(),
            efforts: efforts.iter().map(|e| e.to_string()).collect(),
        };
        let command =
            |name: &str, description: &str| SlashCommand { name: name.into(), description: description.into(), argument_hint: None };
        let version = Some(self.script.version.clone());
        match self.provider {
            Provider::Claude => ChatInfo {
                provider: Provider::Claude,
                version,
                models: vec![
                    model("claude-opus-4-5", "Opus 4.5", &["low", "medium", "high"]),
                    model("claude-sonnet-4-5", "Sonnet 4.5", &["low", "medium", "high"]),
                    model("claude-haiku-4-5", "Haiku 4.5", &[]),
                ],
                commands: vec![command("compact", "Compact the conversation"), command("review", "Review the changes")],
                modes: Vec::new(),
                account: Some("fake@example.com".into()),
                session: None,
            },
            Provider::Agy => ChatInfo {
                provider: Provider::Agy,
                version,
                models: vec![model("gemini-3-pro-high", "Gemini 3 Pro (high)", &[]), model("gemini-3-flash", "Gemini 3 Flash", &[])],
                commands: vec![command("plan", "Plan before acting")],
                modes: ["default", "accept-edits", "plan"].map(str::to_owned).to_vec(),
                account: None,
                session: Some(self.session.clone()),
            },
        }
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
                // agy cancels the prompts it holds for a session not open yet.
                (DriverInput::Interrupt { .. }, false) if self.provider == Provider::Agy => self.cancel_early(),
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
                    self.turn.push(prompt);
                    self.steers.push(text);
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
            DriverInput::SetModel { model } => self.settings.0 = model,
            DriverInput::SetEffort { effort } => self.settings.1 = effort,
            DriverInput::SetMode { mode } => self.settings.2 = Some(mode),
            _ => return,
        }
        let settings = self.settings_event();
        self.emit(settings);
    }

    fn settings_event(&self) -> ChatEvent {
        let (model, effort, mode) = self.settings.clone();
        ChatEvent::Settings { model, effort, mode }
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
        let since_ms = label.map(|_| self.tick());
        self.emit(ChatEvent::Activity { activity: Activity { label: label.map(str::to_owned), since_ms, retry: None, tokens: None } });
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
