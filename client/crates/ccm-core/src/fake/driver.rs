//! `FakeDriverFactory` and `FakeDriver`: in-memory scripted hosts behind the real `DriverFactory` / `ChatDriver`
//! contract. Each driver runs its script on one worker thread that blocks only on its input channel, so its events are
//! deterministic: a turn plays to its end, to a held point or to an open card before the next input is read.
//!
//! Identity follows the real drivers and stores: a Claude prompt line's uuid is its `PromptId` (a merged send lists the
//! earlier ones, a prompt taken mid-turn is a `queued_command` line naming it in `sent_as`), every block's `Settled` uuid
//! is the line the fake file then holds, and Agy prompts never reach the file: each is named by its user step's uuid
//! (`PromptSettled`) before that step is written, as the hosts layer names it before any view's tail shows it.

mod blocks;
mod player;
mod probe;
mod start;
mod turn;

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::{JoinHandle, ThreadId};

use ccm_domain::backend::chat::{ChatEvent, HostExit};
use ccm_domain::backend::request::{RequestAnswer, RequestBody, RequestCard, RequestSource};
use ccm_domain::{Provider, SessionId};

use super::data::ScenarioData;
use super::disk::Disk;
use super::hooks::FakeHooks;
use super::script::{DriverScript, Reply, Start};
use crate::driver::{ChatDriver, DriverError, DriverFactory, DriverInput, DriverSpec, ProbeDone, Sink};
use crate::util::lock;
use player::{Player, Wires};
pub use probe::FakeProbes;

/// What a driver's worker reads.
pub(super) enum Msg {
    Input(Box<DriverInput>),
    /// Look again: a point was released, or the driver was ended from outside.
    Wake,
}

/// A driver's sink, guarded so nothing reaches it after `Exit`, plus what `input` checks without the worker.
pub(super) struct Emitter {
    sink: Sink,
    /// Serializes sends, so events reach the sink in order and none after `Exit`.
    order: Mutex<()>,
    /// Read without `order`, so a hooks wait never waits on a sink call.
    gone: AtomicBool,
    /// The thread inside `sink` (holding `order`), so a driver dropped from inside its own sink call never waits on it.
    sinking: Mutex<Option<ThreadId>>,
    status: Mutex<Status>,
}

#[derive(Default)]
pub(super) struct Status {
    pub(super) live: bool,
    pub(super) running: bool,
    /// Cards open and not yet answered: an answer takes its card at once, as the real drivers do.
    pub(super) cards: Vec<RequestCard>,
    /// Cards an answer took, until they leave the turn: that answer settles them, never a cancel.
    pub(super) answered: Vec<String>,
}

impl Emitter {
    fn new(sink: Sink) -> Emitter {
        Emitter { sink, order: Mutex::new(()), gone: AtomicBool::new(false), sinking: Mutex::new(None), status: Mutex::default() }
    }

    /// Sends `event` unless the driver already sent its `Exit`; whether it was sent.
    pub(super) fn emit(&self, event: ChatEvent) -> bool {
        let _order = lock(&self.order);
        if self.gone.load(Ordering::SeqCst) {
            return false;
        }
        if matches!(event, ChatEvent::Exit { .. }) {
            self.gone.store(true, Ordering::SeqCst);
        }
        *lock(&self.sinking) = Some(std::thread::current().id());
        (self.sink)(event);
        *lock(&self.sinking) = None;
        true
    }

    /// Whether this thread is inside the sink now, so holds `order`.
    fn sinking_here(&self) -> bool {
        *lock(&self.sinking) == Some(std::thread::current().id())
    }

    pub(super) fn is_gone(&self) -> bool {
        self.gone.load(Ordering::SeqCst)
    }

    pub(super) fn status<T>(&self, read: impl FnOnce(&mut Status) -> T) -> T {
        read(&mut lock(&self.status))
    }
}

/// Starts scripted drivers. Clones share scripts, hooks and the disk.
#[derive(Clone, Default)]
pub struct FakeDriverFactory {
    scripts: Arc<Mutex<BTreeMap<SessionId, Scripted>>>,
    /// What a session with no script of its own plays, per provider.
    fresh: Arc<Mutex<BTreeMap<Provider, DriverScript>>>,
    /// The backend's clock, which the activity rows read; with none each driver keeps its own.
    clock: Arc<Mutex<Option<Arc<AtomicI64>>>>,
    starts: Arc<Mutex<Vec<(Provider, DriverSpec)>>>,
    probes: FakeProbes,
    hooks: FakeHooks,
    disk: Disk,
}

/// A session's script; its replies are consumed across every host of the session.
#[derive(Clone)]
struct Scripted {
    script: DriverScript,
    replies: Arc<Mutex<VecDeque<Reply>>>,
}

impl FakeDriverFactory {
    /// No scripts: every session echoes.
    pub fn new() -> FakeDriverFactory {
        FakeDriverFactory::default()
    }

    /// `data`'s scripts, with the disk holding its transcripts.
    pub fn from_scenario(data: &ScenarioData) -> FakeDriverFactory {
        let factory = FakeDriverFactory::new();
        for (session, transcript) in &data.transcripts {
            factory.disk.seed(session.clone(), transcript.turns.clone());
        }
        for (session, script) in &data.scripts {
            factory.script(session.clone(), script.clone());
        }
        lock(&factory.fresh).clone_from(&data.fresh);
        factory.set_probes(&data.probes);
        factory
    }

    /// The activity rows read `clock` (the backend's) from now on.
    pub fn set_clock(&self, clock: Arc<AtomicI64>) {
        *lock(&self.clock) = Some(clock);
    }

    /// What `session`'s hosts play from now on.
    pub fn script(&self, session: SessionId, script: DriverScript) {
        let replies = Arc::new(Mutex::new(script.replies.iter().cloned().collect()));
        lock(&self.scripts).insert(session, Scripted { script, replies });
    }

    pub fn hooks(&self) -> FakeHooks {
        self.hooks.clone()
    }

    pub fn disk(&self) -> Disk {
        self.disk.clone()
    }

    /// Every start asked for so far, oldest first.
    pub fn starts(&self) -> Vec<(Provider, DriverSpec)> {
        lock(&self.starts).clone()
    }

    /// The probes of what a CLI offers: those asked, and a test's answer to one held.
    pub fn probes(&self) -> FakeProbes {
        self.probes.clone()
    }
}

impl DriverFactory for FakeDriverFactory {
    fn start(&self, provider: Provider, spec: DriverSpec, sink: Sink) -> Result<Box<dyn ChatDriver>, DriverError> {
        let host = {
            let mut starts = lock(&self.starts);
            starts.push((provider, spec.clone()));
            starts.len()
        };
        let scripted = lock(&self.scripts).get(&spec.session).cloned();
        let fresh = || {
            let script = lock(&self.fresh).get(&provider).cloned().unwrap_or_else(|| DriverScript::echo(provider));
            let scripted = Scripted { replies: Arc::new(Mutex::new(script.replies.iter().cloned().collect())), script };
            lock(&self.scripts).insert(spec.session.clone(), scripted.clone());
            scripted
        };
        let scripted = scripted.unwrap_or_else(fresh);
        if scripted.script.provider != provider {
            return Err(DriverError::Spawn(format!("{} is scripted as {}", spec.session, scripted.script.provider.as_str())));
        }
        if let Start::SpawnError(why) = &scripted.script.start {
            return Err(DriverError::Spawn(why.clone()));
        }
        let emitter = Arc::new(Emitter::new(sink));
        let (tx, rx) = channel();
        self.hooks.attach(&spec.session, Arc::clone(&emitter), tx.clone());
        let steers = provider == Provider::Agy && steers(&scripted.script.version);
        let clock = lock(&self.clock).clone();
        let wires = Wires { emitter: Arc::clone(&emitter), hooks: self.hooks.clone(), disk: self.disk.clone(), rx, clock };
        let player = Player::new(host, &spec, scripted.script, scripted.replies, wires);
        let worker = std::thread::Builder::new()
            .name(format!("fake-driver-{}", spec.session))
            .spawn(move || player.run())
            .map_err(|e| DriverError::Spawn(e.to_string()))?;
        let (session, hooks) = (spec.session, self.hooks.clone());
        Ok(Box::new(FakeDriver { provider, steers, session, hooks, emitter, tx, worker: Some(worker) }))
    }

    fn probe(&self, provider: Provider, spec: DriverSpec, done: ProbeDone) {
        self.ask(provider, spec, done);
    }
}

/// Whether an agy `version` steers a running turn (1.5.0 and newer).
fn steers(version: &str) -> bool {
    let mut parts = version.split(['.', '-', '+']).map(|p| p.parse::<u32>().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0)) >= crate::agy::STEER_SINCE
}

/// Takes the open card `id` when `answer` fits it, refusing as the real drivers do: no such card, an option it does not
/// offer, a key it does not ask, or an answer of the wrong shape.
fn take_card(status: &mut Status, id: &str, answer: &RequestAnswer) -> Result<(), DriverError> {
    let cards = &mut status.cards;
    let at = cards.iter().position(|c| c.id == id).ok_or_else(|| DriverError::Unsupported(format!("no open request {id}")))?;
    let card = &cards[at];
    let choices: Vec<&str> = match &card.body {
        RequestBody::Permission(p) => p.options.iter().map(|o| o.id.as_str()).collect(),
        RequestBody::Questions { questions } => questions.iter().flat_map(|q| q.options.iter().map(|o| o.value.as_str())).collect(),
    };
    let fits = match (&card.body, answer) {
        (_, RequestAnswer::Dismiss { .. }) => true,
        (RequestBody::Permission(_), RequestAnswer::Permit { option, .. }) => choices.contains(&option.as_str()),
        (RequestBody::Questions { questions }, RequestAnswer::Answers { answers }) => {
            answers.iter().all(|(key, _)| questions.iter().any(|q| q.key == *key))
        }
        // Agy answers a choice either way: a picked option or a question's chosen value.
        (RequestBody::Questions { .. }, RequestAnswer::Permit { option, .. }) => {
            card.source == RequestSource::AgyInteraction && choices.contains(&option.as_str())
        }
        (RequestBody::Permission(_), RequestAnswer::Answers { answers }) => {
            card.source == RequestSource::AgyPermission
                && answers.iter().find_map(|(_, a)| a.chosen.first()).is_some_and(|c| choices.contains(&c.as_str()))
        }
    };
    if !fits {
        return Err(DriverError::Unsupported(format!("{answer:?} for request {id}")));
    }
    cards.remove(at);
    status.answered.push(id.to_owned());
    Ok(())
}

/// One scripted host. Dropping it closes it.
pub struct FakeDriver {
    provider: Provider,
    steers: bool,
    session: SessionId,
    hooks: FakeHooks,
    emitter: Arc<Emitter>,
    tx: Sender<Msg>,
    worker: Option<JoinHandle<()>>,
}

impl ChatDriver for FakeDriver {
    fn provider(&self) -> Provider {
        self.provider
    }

    fn input(&mut self, input: DriverInput) -> Result<(), DriverError> {
        if self.emitter.is_gone() {
            return Err(DriverError::Gone);
        }
        let agy = self.provider == Provider::Agy;
        match &input {
            DriverInput::SendNow if agy => return Err(DriverError::Unsupported("send now: agy steers a running turn instead".into())),
            DriverInput::Withdraw { .. } if agy => return Err(DriverError::Unsupported("withdraw: agy keeps no queue".into())),
            DriverInput::SetUltracode { .. } if agy => return Err(DriverError::Unsupported("ultracode: Claude only".into())),
            DriverInput::Prompt { behind: true, .. } if agy && !self.steers => {
                return Err(DriverError::Unsupported("a prompt mid-turn needs agy 1.5.0 or newer".into()));
            }
            DriverInput::Answer { card, answer } => self.emitter.status(|s| take_card(s, &card.id, answer))?,
            // agy answers every open ask with a cancel as it sends `session/cancel`.
            DriverInput::Interrupt { .. } if agy => self.emitter.status(|s| s.cards.clear()),
            _ => {}
        }
        self.hooks.sent(&self.session, &self.emitter);
        self.tx.send(Msg::Input(Box::new(input))).map_err(|_| DriverError::Gone)
    }

    fn close(&mut self) {
        // The host manager drops a driver from inside the sink its `Exit` called (or as it goes away mid-event): this
        // thread holds `order` then, so it can neither emit nor wait for a worker that may be waiting on `order`.
        let inside = self.emitter.sinking_here();
        if inside {
            self.emitter.gone.store(true, Ordering::SeqCst);
        } else {
            let (live, running) = self.emitter.status(|s| (s.live, s.running));
            let exit = HostExit { code: None, stderr_tail: Vec::new(), closed: true, at_start: !live, during_turn: running };
            self.emitter.emit(ChatEvent::Exit { exit });
        }
        let _ = self.tx.send(Msg::Wake);
        if let Some(worker) = self.worker.take()
            && !inside
            && worker.thread().id() != std::thread::current().id()
        {
            let _ = worker.join();
        }
    }

    fn pgid(&self) -> Option<i32> {
        None
    }
}

impl Drop for FakeDriver {
    fn drop(&mut self) {
        self.close();
    }
}
