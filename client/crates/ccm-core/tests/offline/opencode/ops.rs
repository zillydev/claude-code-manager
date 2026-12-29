//! What can happen to a chat, one thing at a time, and how it is drawn at random.

use ccm_core::driver::DriverInput;
use ccm_domain::backend::chat::SendMode;
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody, RequestCard};
use proptest::prelude::*;
use serde_json::json;

use super::model::{Power, Step};
use super::rig::Rig;

#[derive(Clone, Copy, Debug)]
pub enum Op {
    /// The call thread takes a call to the service, the wire hears an answer, or an event.
    Serve,
    Reply,
    Listen(u8),
    Connect,
    /// The host hears of what the wire said so far.
    Host,
    /// All of the above until nothing moves.
    Quiet,
    Tick,
    Wait(u8),
    Send(Text, SendMode),
    SendNow,
    Stop,
    /// The user answers the oldest card.
    Answer(Reply),
    Model(u8),
    Effort(u8),
    Agent(u8),
    StopTask,
    /// Another client on the same service.
    Foreign,
    ForeignStop,
    ForeignAnswer(bool),
    ForeignModel(u8),
    ForeignCompact,
    /// The session's own work, and its newest subagent's.
    Step(Step),
    Child(Step),
    EndJob,
    Drop,
    Crash,
    StopService,
    /// A terminal starts the stopped service.
    StartService,
    /// The next turn fails before it takes anything.
    Doom,
    /// The answer to the call in flight is lost; the service saw it or not.
    Lose(bool),
    PrivateStart,
    PrivateEnd(bool),
    /// The host closes the chat.
    Close,
    /// Three seconds, in which all that can be heard is.
    Pass,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Text {
    Plain,
    Compact,
    Command,
    /// A command that starts no turn.
    Quiet,
    /// One that starts a subagent and no turn.
    Subagent,
}

#[derive(Clone, Copy, Debug)]
pub enum Reply {
    Allow,
    Deny,
    DenyWithWords,
    Dismiss,
    /// What the service does not take.
    Wrong,
}

pub const MODELS: [&str; 5] = ["stub/m", "stub/wide", "stub/plain", "stub/gone", "nobody/m"];
pub const EFFORTS: [&str; 6] = ["default", "low", "high", "max", "ultra", ""];
pub const MODES: [&str; 4] = ["build", "plan", "general", "nope"];

pub fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        4 => Just(Step::Text),
        1 => Just(Step::Reason),
        4 => Just(Step::Call),
        2 => any::<bool>().prop_map(|save| Step::Ask { save }),
        1 => any::<bool>().prop_map(|drawn| Step::Question { drawn }),
        1 => any::<bool>().prop_map(|drawn| Step::FolderQuestion { drawn }),
        3 => prop_oneof![Just(0), Just(3)].prop_map(|exit| Step::Finish { exit }),
        1 => Just(Step::Background),
        1 => Just(Step::Subagent),
        5 => Just(Step::End),
        1 => Just(Step::Fail),
        1 => Just(Step::Retry),
    ]
}

pub fn talk() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => Just(Op::Serve),
        4 => Just(Op::Reply),
        4 => (1..4u8).prop_map(Op::Listen),
        2 => Just(Op::Connect),
        3 => Just(Op::Host),
        3 => Just(Op::Quiet),
        2 => Just(Op::Tick),
        1 => (0..60u8).prop_map(Op::Wait),
    ]
}

pub fn mode() -> impl Strategy<Value = SendMode> {
    prop_oneof![3 => Just(SendMode::Steer), 1 => Just(SendMode::Queue), 1 => Just(SendMode::Interrupt)]
}

pub fn send() -> impl Strategy<Value = Op> {
    let text = prop_oneof![8 => Just(Text::Plain), 1 => Just(Text::Compact), 1 => Just(Text::Command), 1 => Just(Text::Quiet), 1 => Just(Text::Subagent)];
    (text, mode()).prop_map(|(text, mode)| Op::Send(text, mode))
}

/// Anything but a command, whose prompt nobody signs.
pub fn signed() -> impl Strategy<Value = Op> {
    (prop_oneof![4 => Just(Text::Plain), 1 => Just(Text::Compact)], mode()).prop_map(|(text, mode)| Op::Send(text, mode))
}

/// Anything that stops nothing: a Stop finds a prompt said again a second later somewhere else.
pub fn unhurried() -> impl Strategy<Value = Op> {
    let text = prop_oneof![4 => Just(Text::Plain), 1 => Just(Text::Compact), 1 => Just(Text::Command), 1 => Just(Text::Quiet), 1 => Just(Text::Subagent)];
    (text, prop_oneof![Just(SendMode::Steer), Just(SendMode::Queue)]).prop_map(|(text, mode)| Op::Send(text, mode))
}

/// A terminal's prompt sent in the same moment as a command may be taken for the one it makes: no run has both.
pub fn without_mix_up(ops: &mut Vec<Op>, commands: bool) {
    if commands {
        ops.retain(|op| !matches!(op, Op::Foreign));
    }
}

pub fn has_command(ops: &[Op]) -> bool {
    ops.iter().any(|op| matches!(op, Op::Send(Text::Command | Text::Subagent, _)))
}

/// A prompt that stops nothing.
pub fn waiting() -> impl Strategy<Value = Op> {
    prop_oneof![Just(SendMode::Steer), Just(SendMode::Queue)].prop_map(|mode| Op::Send(Text::Plain, mode))
}

pub fn reply() -> impl Strategy<Value = Op> {
    prop_oneof![Just(Reply::Allow), Just(Reply::Deny), Just(Reply::DenyWithWords), Just(Reply::Dismiss), Just(Reply::Wrong)]
        .prop_map(Op::Answer)
}

pub fn user(send: impl Strategy<Value = Op>) -> impl Strategy<Value = Op> {
    prop_oneof![
        6 => send,
        1 => Just(Op::SendNow),
        3 => Just(Op::Stop),
        2 => reply(),
        1 => (0..5u8).prop_map(Op::Model),
        1 => (0..6u8).prop_map(Op::Effort),
        1 => (0..4u8).prop_map(Op::Agent),
        1 => Just(Op::StopTask),
    ]
}

pub fn foreign() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => Just(Op::Foreign),
        2 => Just(Op::ForeignStop),
        2 => any::<bool>().prop_map(Op::ForeignAnswer),
        1 => (0..3u8).prop_map(Op::ForeignModel),
        1 => Just(Op::ForeignCompact),
    ]
}

pub fn work() -> impl Strategy<Value = Op> {
    prop_oneof![8 => step().prop_map(Op::Step), 2 => step().prop_map(Op::Child), 1 => Just(Op::EndJob)]
}

pub fn fault() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => Just(Op::Drop),
        2 => Just(Op::Crash),
        1 => Just(Op::StopService),
        2 => Just(Op::StartService),
        1 => Just(Op::Doom),
        2 => any::<bool>().prop_map(Op::Lose),
    ]
}

pub fn private() -> impl Strategy<Value = Op> {
    prop_oneof![2 => Just(Op::PrivateStart), 1 => any::<bool>().prop_map(Op::PrivateEnd)]
}

/// Everything at once.
pub fn life(send: impl Strategy<Value = Op>) -> impl Strategy<Value = Vec<Op>> {
    let op = prop_oneof![10 => talk(), 4 => user(send), 2 => foreign(), 6 => work(), 1 => fault()];
    proptest::collection::vec(op, 1..90)
}

impl Rig {
    pub fn run(&mut self, ops: &[Op]) {
        for op in ops {
            self.op(*op);
        }
    }

    pub fn op(&mut self, op: Op) {
        match op {
            Op::Serve => _ = self.serve(),
            Op::Reply => _ = self.reply(),
            Op::Listen(n) => {
                for _ in 0..n {
                    self.listen();
                }
            }
            Op::Connect => _ = self.connect(),
            Op::Host => while self.host() {},
            Op::Quiet => self.quiet(),
            Op::Tick => _ = self.tick(),
            Op::Wait(ms) => self.service.now += i64::from(ms),
            Op::Send(text, mode) => {
                let text = match text {
                    Text::Plain => "do it",
                    Text::Compact => "/compact",
                    Text::Command => "/hello you",
                    Text::Quiet => "/quiet",
                    Text::Subagent => "/sub",
                };
                self.send(text, mode);
            }
            Op::SendNow => self.send_now(),
            Op::Stop => self.stop(),
            Op::Answer(reply) => {
                if let Some(card) = self.cards.values().find(|c| !self.watch.answered.contains(&c.id)).cloned() {
                    self.answer(&card.id, answer_of(&card, reply));
                }
            }
            Op::Model(n) => self.set(DriverInput::SetModel { model: Some(MODELS[usize::from(n)].to_owned()) }),
            Op::Effort(n) => {
                self.set(DriverInput::SetEffort { effort: Some(EFFORTS[usize::from(n)].to_owned()).filter(|e| !e.is_empty()) })
            }
            Op::Agent(n) => self.set(DriverInput::SetMode { mode: MODES[usize::from(n)].to_owned() }),
            Op::StopTask => {
                if let Some(task) = self.tasks().first() {
                    self.set(DriverInput::StopTask { task: task.id.clone() });
                }
            }
            Op::EndJob => {
                let job = self.service.jobs.iter().find(|j| j.info["kind"] == "shell").map(|j| j.id.clone());
                job.into_iter().for_each(|id| self.service.end_job(&id, "completed", false));
            }
            Op::Drop => self.drop_stream(),
            Op::Crash => self.crash(),
            Op::StopService => self.stop_service(),
            Op::StartService => self.service.start(),
            Op::Doom => self.service.doomed = true,
            Op::Lose(seen) => _ = self.lose(seen),
            Op::PrivateEnd(killed) => self.service.private_end(killed),
            Op::Close => self.close(),
            Op::Pass => self.flow_for(3000),
            op => {
                if let Some(root) = self.service.root().filter(|_| self.service.power == Power::On) {
                    self.service_op(op, &root);
                }
            }
        }
    }

    /// What another client, another program or the session's own work does on a service that runs.
    fn service_op(&mut self, op: Op, root: &str) {
        match op {
            Op::Foreign => self.service.foreign_prompt(root),
            Op::ForeignStop => _ = self.service.interrupt(root),
            Op::ForeignAnswer(allow) => {
                if let Some(card) = self.service.cards.first().map(|c| c.id.clone()) {
                    self.service.settle_card(&card, if allow { "once" } else { "reject" }, allow);
                }
            }
            Op::ForeignModel(n) => {
                let model = MODELS[usize::from(n)].trim_start_matches("stub/");
                self.foreign_call("/model", json!({"model": {"providerID": "stub", "id": model}}));
            }
            Op::ForeignCompact => {
                let id = format!("msg_{}", self.service.id());
                self.foreign_call("/compact", json!({"id": id}));
            }
            Op::Step(step) => _ = self.service.step(root, step),
            Op::Child(step) => {
                let child = self.service.sessions.iter().rev().find(|(_, s)| s.parent.is_some()).map(|(id, _)| id.clone());
                if let Some(id) = child {
                    self.service.step(&id, step);
                }
            }
            // A program that starts its server on the database knows nothing of the service's turn, but these do.
            Op::PrivateStart => self.service.private_start(root),
            op => panic!("{op:?} is not the service's"),
        }
    }

    /// What a client may ask for though the service has no such thing.
    fn set(&mut self, input: DriverInput) {
        if !self.try_input(input) {
            self.watch.refusals += 1;
        }
    }
}

pub fn answer_of(card: &RequestCard, reply: Reply) -> RequestAnswer {
    match (&card.body, reply) {
        (_, Reply::Dismiss) => RequestAnswer::Dismiss { reason: None, interrupt: true },
        (RequestBody::Permission(_), Reply::Allow | Reply::Wrong) => RequestAnswer::Permit { option: "once".into(), reason: None },
        (RequestBody::Permission(_), Reply::Deny) => RequestAnswer::Permit { option: "reject".into(), reason: None },
        (RequestBody::Permission(_), Reply::DenyWithWords) => RequestAnswer::Permit { option: "reject".into(), reason: Some("no".into()) },
        (RequestBody::Questions { .. }, Reply::Deny | Reply::DenyWithWords) => RequestAnswer::Dismiss { reason: None, interrupt: false },
        (RequestBody::Questions { questions }, reply) => {
            let question = &questions[0];
            let typed = (matches!(reply, Reply::Wrong) && question.other.is_some()).then(|| "bad".to_owned());
            let chosen = if typed.is_none() { vec![question.options[0].value.clone()] } else { Vec::new() };
            RequestAnswer::Answers { answers: vec![(question.key.clone(), Answer { chosen, typed })] }
        }
    }
}
