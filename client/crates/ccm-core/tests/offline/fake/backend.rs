//! `FakeBackend` through `Backend` alone, as a window drives it: every scenario answers and opens, its mid-turn
//! sessions report where they are, a chat turn settles into the transcript with nothing drawn twice, the store answers
//! every command, and a conversation reads the same through the backend as through `Hosts` over the fake drivers.

mod chat;
mod chat_states;
mod errors;
mod parity;
mod restart;
mod scenarios;
mod store;

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use ccm_core::fake::{BackendHooks, FakeBackend, SCENARIO_WINDOW, ScenarioData, scenario_data};
use ccm_core::{Backend, Command, Event};
use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::chat::{ChatCommand, ChatEnvelope, ChatEvent, ChatSnapshot, PromptId};
use ccm_domain::backend::transcript::Transcript;
use ccm_domain::{SessionId, SessionRow};

use crate::NEVER;

pub const MAIN: &str = SCENARIO_WINDOW;

pub fn data(name: &str) -> ScenarioData {
    scenario_data(name).unwrap_or_else(|| panic!("no scenario {name}"))
}

/// A scenario's session `ns`, as its data numbers it.
pub fn sid(ns: u32) -> SessionId {
    SessionId::new(format!("{ns:08x}-5e55-4000-8000-{ns:012x}")).unwrap_or_else(|e| panic!("{e}"))
}

/// A backend and every event it sent, waited for through its waker.
pub struct Fb {
    pub backend: FakeBackend,
    pub hooks: BackendHooks,
    woke: Receiver<()>,
    pub seen: Vec<Event>,
    /// Where the next `until` starts looking: just after the event the last one found.
    cursor: usize,
    prompts: u32,
}

impl Fb {
    pub fn new(name: &str) -> Fb {
        Fb::on(FakeBackend::scenario(name).unwrap_or_else(|| panic!("no scenario {name}")))
    }

    pub fn on(backend: FakeBackend) -> Fb {
        let (tx, woke) = channel();
        backend.add_waker(Arc::new(move || {
            tx.send(()).ok();
        }));
        let hooks = backend.hooks();
        Fb { backend, hooks, woke, seen: Vec::new(), cursor: 0, prompts: 0 }
    }

    pub fn send(&mut self, command: Command) {
        self.backend.send(command);
    }

    /// Every event sent so far, the ones queued now included.
    pub fn drain(&mut self) -> &[Event] {
        self.seen.extend(self.backend.drain());
        &self.seen
    }

    /// Skips every event sent so far: the next `until` looks only at later ones.
    pub fn skip(&mut self) {
        self.drain();
        self.cursor = self.seen.len();
    }

    /// Waits for the first event after the one the last `until` found that `done` accepts.
    pub fn until(&mut self, what: &str, done: impl Fn(&Event) -> bool) -> Event {
        let from = self.cursor;
        loop {
            self.drain();
            if let Some(at) = self.seen[self.cursor..].iter().position(&done) {
                self.cursor += at + 1;
                return self.seen[self.cursor - 1].clone();
            }
            self.cursor = self.seen.len();
            if self.woke.recv_timeout(NEVER).is_err() {
                panic!("no {what}; saw {:#?}", &self.seen[from..]);
            }
        }
    }

    pub fn chat(&mut self, session: &SessionId, command: ChatCommand) {
        self.send(Command::Chat { session: session.clone(), window: MAIN.into(), command });
    }

    /// Sends `text` from the scenario's window under a new prompt id.
    pub fn prompt(&mut self, session: &SessionId, text: &str) -> PromptId {
        self.prompts += 1;
        let prompt = PromptId(format!("{}-f000-{:012x}", &session.as_str()[..18], self.prompts));
        self.chat(session, ChatCommand::Send { prompt: prompt.clone(), text: text.into(), images: Vec::new() });
        prompt
    }

    /// Waits for `session`'s next chat event `done` accepts.
    pub fn chat_until(&mut self, session: &SessionId, what: &str, done: impl Fn(&ChatEvent) -> bool) -> ChatEnvelope {
        let Event::Chat(envelope) = self.until(what, |e| matches!(e, Event::Chat(env) if env.session == *session && done(&env.event)))
        else {
            panic!("not a chat event")
        };
        envelope
    }

    /// The snapshot a window attaching to `session` now gets.
    pub fn snapshot(&mut self, session: &SessionId) -> ChatSnapshot {
        self.chat(session, ChatCommand::Snapshot);
        let envelope = self.chat_until(session, "the snapshot", |e| matches!(e, ChatEvent::Snapshot { .. }));
        let ChatEvent::Snapshot { snapshot } = envelope.event else { panic!("not a snapshot") };
        *snapshot
    }

    /// The list as `LoadSessions` answers it now.
    pub fn rows(&mut self) -> Vec<SessionRow> {
        self.skip();
        self.send(Command::LoadSessions);
        let Event::Sessions(rows) = self.until("the list", |e| matches!(e, Event::Sessions(_))) else { panic!("not the list") };
        rows
    }

    pub fn open(&mut self, view: u64, session: &SessionId, branch: Option<&str>) -> Transcript {
        self.send(Command::OpenTranscript { view, session: session.clone(), branch: branch.map(str::to_owned) });
        let event = self
            .until("the transcript", |e| matches!(e, Event::Transcript { view: v, .. } if *v == view) || matches!(e, Event::Failed { .. }));
        let Event::Transcript { transcript, .. } = event else { panic!("{session} did not open: {event:?}") };
        transcript
    }

    /// Every host as the backend last said.
    pub fn activity(&mut self) -> Vec<SessionActivity> {
        self.drain();
        self.seen.iter().rev().find_map(|e| if let Event::Activity(a) = e { Some(a.clone()) } else { None }).unwrap_or_default()
    }

    /// `session`'s chat events so far, in order.
    pub fn chats(&mut self, session: &SessionId) -> Vec<ChatEvent> {
        self.drain();
        let of = |e: &Event| if let Event::Chat(env) = e { (env.session == *session).then(|| env.event.clone()) } else { None };
        self.seen.iter().filter_map(of).collect()
    }

    /// Waits until `session`'s driver took every input and parked, and names where.
    pub fn settle(&mut self, session: &SessionId) -> String {
        let at = self.hooks.wait_settled(session, NEVER).unwrap_or_else(|| panic!("{session} never settled"));
        self.drain();
        at
    }
}
