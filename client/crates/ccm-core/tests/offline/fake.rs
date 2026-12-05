//! The fake drivers and the scenario data: every scenario is internally consistent, every scripted driver driven through
//! `ChatDriver::input` emits a stream `machines::host::LiveTurn` joins onto the fake file with nothing drawn twice and
//! nothing left live once the turn settles, and held points stop a driver without a single sleep (waits are condvar and
//! channel waits that `NEVER` only bounds).

mod agy;
mod backend;
mod cards;
mod claude;
mod content;
mod hooks;
mod scenarios;
mod sweep;

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, PoisonError};

use ccm_core::driver::{ChatDriver, DriverError, DriverFactory, DriverInput, DriverSpec};
use ccm_core::fake::FakeDriverFactory;
use ccm_core::fake::FakeHooks;
use ccm_domain::backend::chat::{ChatEvent, PromptId};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody, RequestCard};
use ccm_domain::backend::transcript::Turn;
use ccm_domain::machines::host::{LiveTurn, ViewItem};
use ccm_domain::{Provider, SessionId};

use crate::NEVER;

/// A session id for tests that need no scenario.
pub fn session(n: u32) -> SessionId {
    SessionId::new(format!("{n:08x}-7e57-4000-8000-{n:012x}")).unwrap_or_else(|e| panic!("{e}"))
}

/// A start for `session` that the fake reads only for its session and settings.
pub fn spec(session: &SessionId) -> DriverSpec {
    DriverSpec {
        session: session.clone(),
        cwd: "/fake/code".into(),
        resume: true,
        program: "fake".into(),
        program_args: Vec::new(),
        env: Vec::new(),
        env_remove: Vec::new(),
        model: None,
        effort: None,
        mode: None,
        ultracode: false,
        title: None,
    }
}

/// One fake host, its events and a window's live fold of them.
pub struct Host {
    pub factory: FakeDriverFactory,
    pub hooks: FakeHooks,
    pub session: SessionId,
    pub driver: Box<dyn ChatDriver>,
    /// Each event with what the file held as it was sent.
    events: Receiver<(ChatEvent, Vec<Turn>)>,
    pub live: LiveTurn,
    /// Every event so far, in order.
    pub seen: Vec<ChatEvent>,
    prompts: u32,
}

impl Host {
    pub fn start(factory: &FakeDriverFactory, provider: Provider, session: SessionId) -> Result<Host, DriverError> {
        let (tx, events) = channel();
        let tx = Mutex::new(tx);
        let (disk, file) = (factory.disk(), session.clone());
        let sink = Arc::new(move |e: ChatEvent| {
            let _ = tx.lock().unwrap_or_else(PoisonError::into_inner).send((e, disk.turns(&file)));
        });
        let driver = factory.start(provider, DriverSpec { program: provider.as_str().into(), ..spec(&session) }, sink)?;
        let hooks = factory.hooks();
        Ok(Host { factory: factory.clone(), hooks, session, driver, events, live: LiveTurn::new(), seen: Vec::new(), prompts: 0 })
    }

    /// Sends a prompt as the host manager would: the window's fold hears it first.
    pub fn prompt(&mut self, text: &str, behind: bool) -> PromptId {
        self.prompts += 1;
        let prompt = PromptId(format!("{}-b000-{:012x}", &self.session.as_str()[..18], self.prompts));
        self.send(prompt.clone(), text, behind);
        prompt
    }

    pub fn send(&mut self, prompt: PromptId, text: &str, behind: bool) {
        self.live.sent(prompt.clone(), text.to_owned(), behind);
        let input = DriverInput::Prompt { prompt, text: text.to_owned(), images: Vec::new(), behind };
        self.driver.input(input).unwrap_or_else(|e| panic!("prompt refused: {e}"));
    }

    pub fn input(&mut self, input: DriverInput) -> Result<(), DriverError> {
        self.driver.input(input)
    }

    /// Waits until the driver parks anywhere with every input taken, folds what it sent, and names where it parked.
    pub fn settle(&mut self) -> (String, Vec<ChatEvent>) {
        let at = self.hooks.wait_settled(&self.session, NEVER).unwrap_or_else(|| panic!("{} never settled", self.session));
        (at, self.drain())
    }

    /// Waits until the driver parks at `point`, then folds what it sent.
    pub fn parked_at(&mut self, point: &str) -> Vec<ChatEvent> {
        assert!(self.hooks.wait_parked(&self.session, point, NEVER), "{} never parked at {point}", self.session);
        self.drain()
    }

    /// Every event already sent (a parked driver has sent all it will until it moves), folded into the live turn. After
    /// each one, the view over the file as it stood then draws nothing twice.
    pub fn drain(&mut self) -> Vec<ChatEvent> {
        let mut new = Vec::new();
        for (event, file) in self.events.try_iter() {
            self.live.apply(&event);
            check_view(&self.live, &file);
            new.push(event);
        }
        self.seen.extend(new.iter().cloned());
        new
    }

    pub fn turns(&self) -> Vec<Turn> {
        self.factory.disk().turns(&self.session)
    }

    /// The view now: nothing drawn twice.
    pub fn check_view(&self) {
        check_view(&self.live, &self.turns());
    }

    /// The turn settled: nothing drawn twice, nothing left live, and every `Settled` uuid is a line on the file.
    pub fn check_settled(&mut self) {
        let turns = self.turns();
        self.live.hand_over(&turns);
        check_view(&self.live, &turns);
        let view = self.live.view(&turns);
        assert_eq!(view.len(), turns.len(), "{}: live remainder after the settle: {view:#?}", self.session);
        let lines: HashSet<&str> = turns.iter().flat_map(|t| t.uuids.iter().map(String::as_str)).collect();
        for event in &self.seen {
            if let ChatEvent::Settled { uuid, .. } = event {
                assert!(lines.contains(uuid.as_str()), "{}: settled {uuid} is not on the file", self.session);
            }
        }
    }
}

/// No item of `view(turns)` stands for a line `turns` already holds, and no live block or prompt draws twice.
pub fn check_view(live: &LiveTurn, turns: &[Turn]) {
    let mut held: HashSet<&str> = HashSet::new();
    for turn in turns {
        held.insert(turn.uuid.as_str());
        held.extend(turn.uuids.iter().map(String::as_str));
        held.extend(turn.sent_as.as_deref());
        held.extend(turn.merged_uuids.iter().map(String::as_str));
    }
    let (mut blocks, mut prompts) = (HashSet::new(), HashSet::new());
    for item in live.view(turns) {
        match item {
            ViewItem::Turn(_) => {}
            ViewItem::Reply { blocks: live_blocks, .. } => {
                for b in live_blocks {
                    assert!(b.uuid.as_deref().is_none_or(|u| !held.contains(u)), "block {:?} drawn live and settled", b.uuid);
                    assert!(blocks.insert((b.message_id.clone(), b.index)), "block {}#{} drawn twice", b.message_id, b.index);
                }
            }
            ViewItem::Prompt(item) => {
                for p in item.prompts {
                    assert!(!held.contains(p.prompt.0.as_str()), "prompt {} drawn live and settled", p.prompt.0);
                    assert!(prompts.insert(p.prompt.clone()), "prompt {} drawn twice", p.prompt.0);
                }
            }
            ViewItem::Output(o) => {
                assert!(o.uuid.as_deref().is_none_or(|u| !held.contains(u)), "output {:?} drawn live and settled", o.uuid);
            }
        }
    }
}

/// The answer a user picking the first choice gives `card` (typed text where there is no choice).
pub fn first_choice(card: &RequestCard) -> RequestAnswer {
    match &card.body {
        RequestBody::Questions { questions } => RequestAnswer::Answers {
            answers: questions
                .iter()
                .map(|q| {
                    let chosen = q.options.first().map(|o| vec![o.value.clone()]).unwrap_or_default();
                    (q.key.clone(), Answer { chosen, typed: q.options.is_empty().then(|| "typed".to_owned()) })
                })
                .collect(),
        },
        RequestBody::Permission(p) => {
            RequestAnswer::Permit { option: p.options.first().map(|o| o.id.clone()).unwrap_or_default(), reason: None }
        }
    }
}

/// The last card `events` raised.
pub fn last_card(events: &[ChatEvent]) -> Option<RequestCard> {
    events.iter().rev().find_map(|e| match e {
        ChatEvent::Request { card } => Some(card.clone()),
        _ => None,
    })
}

/// The kind names of `events`, for order checks.
pub fn kinds(events: &[ChatEvent]) -> Vec<String> {
    events.iter().map(|e| serde_json::to_value(e).ok().and_then(|v| v["kind"].as_str().map(str::to_owned)).unwrap_or_default()).collect()
}
