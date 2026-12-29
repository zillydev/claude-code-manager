//! One conversation on a real CLI through `RealBackend`: the test's own sandbox (`live_sandbox`) as the roots and working
//! folder, a config dir of its own, every event kept in order with when it was drained, and every wait for an event itself
//! (drained after the waker), bounded by `timing::REAL_CLI_EVENT`.

mod files;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Instant;

use ccm_core::opencode::{HOME_VAR, Home};
use ccm_core::persist::{ConfigDir, Opener, RecordingOpener};
use ccm_core::process::wait_group_gone;
use ccm_core::real::{LoginEnv, RealBackend, RealConfig};
use ccm_core::timing;
use ccm_domain::backend::chat::{ChatCommand, ChatEnvelope, ChatEvent, ChatSnapshot, PromptId, SendMode};
use ccm_domain::backend::transcript::{Transcript, Turn};
use ccm_domain::machines::host::LiveTurn;
use ccm_domain::{Command, Event, Provider, SessionId};
use claude_code_manager_core::store::opencode::testkit::model::{Say, script};
use serde_json::{Value, json};

use crate::live_sandbox::{OpenCode, Sandbox};
use crate::scenarios::answers;

pub const MAIN: &str = "main#1";

/// A prompt sent: how many events were seen before it (so a live fold replays it where it happened), and when.
struct Sent {
    at: usize,
    prompt: PromptId,
    text: String,
    when: Instant,
}

/// How a turn ended, the host generation that ended it, and the `TurnEnded`'s index in `Rig::seen`.
pub struct Ended {
    pub ok: bool,
    pub interrupted: bool,
    pub host: u64,
    pub at: usize,
}

pub struct Rig {
    pub backend: RealBackend,
    pub provider: Provider,
    wakes: mpsc::Receiver<()>,
    pub seen: Vec<Event>,
    /// When each of `seen` was drained, for ordering and latency.
    pub seen_at: Vec<Instant>,
    /// The conversation's ids, oldest first: the one `NewSession` minted, then any agy named it (`SessionRekeyed`).
    ids: Vec<SessionId>,
    sends: Vec<Sent>,
    /// The indexes in `seen` of the refusals the test asked for, which `finish` does not complain of.
    refusals: BTreeSet<usize>,
    /// Every process group a host of the conversation ran in.
    groups: BTreeSet<i32>,
    pub claude_dir: PathBuf,
    pub agy_home: PathBuf,
    /// Codex's `CODEX_HOME`, whose `sessions/` and `archived_sessions/` hold its rollouts.
    pub codex_home: PathBuf,
    pub cwd: PathBuf,
    name: &'static str,
    started: Instant,
    /// The installed OpenCode, in an OpenCode test. It goes after the backend.
    opencode: Option<OpenCode>,
    config: tempfile::TempDir,
}

impl Rig {
    /// A backend over a fresh sandbox, with a window open and listening, and a new conversation in a working folder
    /// inside it, put on `provider` as a window's first send puts it (`SetProvider`).
    pub fn new(name: &'static str, provider: Provider) -> Rig {
        let rig = Rig::minted(name, provider);
        rig.chat(ChatCommand::SetProvider { provider });
        rig
    }

    /// `new`, with the conversation left on no provider, as `NewSession` mints it; `provider` names its working folder
    /// and the CLI whose files and log lines the rig reads.
    pub fn minted(name: &'static str, provider: Provider) -> Rig {
        let sandbox = Sandbox::new();
        let opencode = (provider == Provider::OpenCode).then(|| sandbox.opencode(Some(&Value::Null)));
        Rig::on(&sandbox, opencode, name, provider)
    }

    /// `new` for OpenCode, whose settings are the scripted model's and `settings`.
    pub fn on_opencode(name: &'static str, settings: Value) -> Rig {
        let rig = Rig::on_opencode_later(name, settings);
        rig.chat(ChatCommand::SetProvider { provider: Provider::OpenCode });
        rig
    }

    /// `on_opencode`, with nothing asked of it yet, so that no service runs.
    pub fn on_opencode_later(name: &'static str, settings: Value) -> Rig {
        let sandbox = Sandbox::new();
        let opencode = sandbox.opencode(Some(&settings));
        Rig::on(&sandbox, Some(opencode), name, Provider::OpenCode)
    }

    /// `new` for OpenCode with its own vendor's `key` in place of the scripted model.
    pub fn signed_in_to_opencode(name: &'static str, key: &str) -> Rig {
        let sandbox = Sandbox::new();
        let opencode = sandbox.opencode(None);
        opencode.service("start");
        let sign_in = json!({ "integrationID": "opencode", "value": { "type": "key", "key": key } });
        assert_eq!(opencode.ask("POST", "/api/credential", &sign_in).0, 200, "OpenCode took no key");
        let rig = Rig::on(&sandbox, Some(opencode), name, Provider::OpenCode);
        rig.chat(ChatCommand::SetProvider { provider: Provider::OpenCode });
        rig
    }

    fn on(sandbox: &Sandbox, opencode: Option<OpenCode>, name: &'static str, provider: Provider) -> Rig {
        let cwd = sandbox.workdir(provider, name);
        let (claude_dir, agy_home, codex_home) = (sandbox.claude.clone(), sandbox.agy_home.clone(), sandbox.codex_root());
        let config = tempfile::tempdir().unwrap_or_else(|e| panic!("config dir: {e}"));
        let cfg = RealConfig {
            claude_root: claude_dir.clone(),
            claude_config_dir: Some(claude_dir.clone()),
            agy_root: sandbox.agy_store(),
            codex_root: sandbox.codex_root(),
            opencode: Home::from_vars(|key| (key == HOME_VAR).then(|| sandbox.opencode_home().into()), None).unwrap(),
            agy_home: Ok(agy_home.clone()),
            config_dir: ConfigDir::new(config.path()),
            cache_dir: None,
            open_cache: None,
            claude_binary: None,
            home: if opencode.is_some() { Some(sandbox.home()) } else { std::env::home_dir() },
            login_env: Arc::new(LoginEnv::with_path(Some(sandbox.path()))),
            opener: Arc::new(RecordingOpener::new()) as Arc<dyn Opener>,
            dev_build: false,
            local_offset: Arc::new(|_| 0),
            clock: ccm_core::real::wall_clock(),
            poll_interval: Some(ccm_core::timing::DISCOVERY_POLL),
            shims: None,
            live: None,
        };
        let backend = RealBackend::new(cfg).unwrap_or_else(|e| panic!("backend: {e}"));
        let (tx, wakes) = mpsc::channel();
        backend.add_waker(Arc::new(move || {
            tx.send(()).ok();
        }));
        let mut rig = Rig {
            backend,
            provider,
            wakes,
            seen: Vec::new(),
            seen_at: Vec::new(),
            ids: Vec::new(),
            sends: Vec::new(),
            refusals: BTreeSet::new(),
            groups: BTreeSet::new(),
            claude_dir,
            agy_home,
            codex_home,
            cwd,
            name,
            started: Instant::now(),
            opencode,
            config,
        };
        rig.send(Command::WindowOpened { key: MAIN.into(), window_number: Some(1) });
        rig.send(Command::WindowListening { key: MAIN.into() });
        rig.send(Command::NewSession { cwd: rig.cwd.display().to_string(), ask: 1 });
        let at = rig.wait(0, "the new session", |e| matches!(e, Event::SessionCreated { .. }));
        let Event::SessionCreated { session, .. } = &rig.seen[at] else { panic!("not a SessionCreated") };
        let session = session.clone();
        rig.learn(session);
        rig
    }

    /// The installed OpenCode, its service and what a user's terminal does beside ccm.
    pub fn opencode(&self) -> &OpenCode {
        self.opencode.as_ref().unwrap_or_else(|| panic!("{} runs no OpenCode", self.name))
    }

    pub fn send(&self, command: Command) {
        self.backend.send(command);
    }

    /// The conversation's id now.
    pub fn session(&self) -> SessionId {
        self.ids.last().cloned().unwrap_or_else(|| panic!("no session yet"))
    }

    /// Whether the conversation was ever known as `id`.
    pub fn named(&self, id: &SessionId) -> bool {
        self.ids.contains(id)
    }

    /// Carries the conversation on as `id`, a session the test made from it (a fork).
    pub fn follow(&mut self, id: SessionId) {
        self.learn(id);
    }

    fn learn(&mut self, id: SessionId) {
        crate::live_sandbox::record("sessions", &[id.to_string()]);
        self.ids.push(id);
    }

    /// Takes the queued events, following the conversation through a rekey.
    pub fn drain(&mut self) {
        for event in self.backend.drain() {
            if let Event::SessionRekeyed { from, to } = &event
                && self.named(from)
                && !self.named(to)
            {
                self.learn(to.clone());
            }
            self.seen.push(event);
            self.seen_at.push(Instant::now());
        }
    }

    /// How many events were seen so far: where a later wait starts looking.
    pub fn mark(&mut self) -> usize {
        self.drain();
        self.seen.len()
    }

    /// The index of the first event at or after `from` that `done` accepts, waiting for it.
    pub fn wait(&mut self, from: usize, what: &str, done: impl Fn(&Event) -> bool) -> usize {
        self.wait_ids(from, what, |e, _| done(e))
    }

    /// `wait`, with `done` also given the conversation's ids as known after each drain.
    fn wait_ids(&mut self, from: usize, what: &str, done: impl Fn(&Event, &[SessionId]) -> bool) -> usize {
        let deadline = Instant::now() + timing::REAL_CLI_EVENT;
        let mut looked = from;
        loop {
            self.drain();
            if let Some(at) = self.seen.iter().skip(looked).position(|e| done(e, &self.ids)) {
                return looked + at;
            }
            looked = self.seen.len().max(from);
            if self.wakes.recv_timeout(deadline.saturating_duration_since(Instant::now())).is_err() {
                panic!(
                    "{} ({}): no {what} within {:?}; saw {:#?}",
                    self.name,
                    self.provider.as_str(),
                    timing::REAL_CLI_EVENT,
                    &self.seen[from..]
                );
            }
        }
    }

    /// The conversation's first chat event at or after `from` that `done` accepts, with its index in `seen`.
    pub fn chat_wait_at(&mut self, from: usize, what: &str, done: impl Fn(&ChatEvent) -> bool) -> (usize, ChatEnvelope) {
        let at = self.wait_ids(from, what, |e, ids| matches!(e, Event::Chat(env) if ids.contains(&env.session) && done(&env.event)));
        let Event::Chat(env) = &self.seen[at] else { panic!("not a chat event") };
        (at, env.clone())
    }

    /// The conversation's first chat event at or after `from` that `done` accepts.
    pub fn chat_wait(&mut self, from: usize, what: &str, done: impl Fn(&ChatEvent) -> bool) -> ChatEnvelope {
        self.chat_wait_at(from, what, done).1
    }

    /// The conversation's chat events in `seen[from..to]` (`to` past the end: all of them).
    pub fn chats_in(&self, from: usize, to: usize) -> Vec<&ChatEnvelope> {
        self.seen[from..to.min(self.seen.len())]
            .iter()
            .filter_map(|e| if let Event::Chat(env) = e { Some(env) } else { None })
            .filter(|env| self.named(&env.session))
            .collect()
    }

    /// The conversation's chat events at or after `from`.
    pub fn chats(&self, from: usize) -> Vec<&ChatEnvelope> {
        self.chats_in(from, usize::MAX)
    }

    /// The text the conversation's deltas streamed in `seen[from..to]`.
    pub fn streamed(&self, from: usize, to: usize) -> String {
        self.chats_in(from, to)
            .iter()
            .filter_map(|env| if let ChatEvent::Delta { text, .. } = &env.event { Some(text.as_str()) } else { None })
            .collect()
    }

    pub fn chat(&self, command: ChatCommand) {
        let pin = matches!(command, ChatCommand::SetProvider { provider: Provider::Agy }) && self.provider == Provider::Agy;
        self.send(Command::Chat { session: self.session(), window: MAIN.into(), command });
        if pin {
            self.chat(ChatCommand::SetModel { model: Some("gemini-4-carbon-low".into()) });
        }
    }

    pub fn prompt(&mut self, text: &str) -> PromptId {
        self.prompt_as(text, SendMode::Queue)
    }

    /// `text` in the given mode. To OpenCode's scripted model it also says how it is answered.
    pub fn prompt_as(&mut self, text: &str, mode: SendMode) -> PromptId {
        let scripted = self.opencode.as_ref().is_some_and(|opencode| opencode.model.is_some());
        let answers = if scripted { answers(text) } else { Vec::new() };
        self.ask(text, &answers.iter().map(Vec::as_slice).collect::<Vec<_>>(), mode)
    }

    /// `prompt_as`, answered by OpenCode's scripted model with `answers`, one to each of its requests.
    pub fn ask(&mut self, text: &str, answers: &[&[Say]], mode: SendMode) -> PromptId {
        let text = if answers.is_empty() { text.to_owned() } else { format!("{text}{}", script(answers)) };
        let prompt = PromptId(uuid::Uuid::new_v4().to_string());
        let at = self.mark();
        self.sends.push(Sent { at, prompt: prompt.clone(), text: text.clone(), when: Instant::now() });
        self.chat(ChatCommand::Send { prompt: prompt.clone(), text, images: Vec::new(), mode });
        prompt
    }

    /// How long after `prompt` was sent the event at `seen[at]` was drained, in ms.
    pub fn ms_after(&self, prompt: &PromptId, at: usize) -> u128 {
        let sent = self.sends.iter().find(|s| s.prompt == *prompt).unwrap_or_else(|| panic!("{prompt:?} was never sent"));
        self.seen_at[at].saturating_duration_since(sent.when).as_millis()
    }

    /// The session's snapshot, as a window attaching now would get it.
    pub fn snapshot(&mut self, session: &SessionId) -> ChatSnapshot {
        let from = self.mark();
        self.send(Command::Chat { session: session.clone(), window: MAIN.into(), command: ChatCommand::Snapshot });
        let env = self.chat_wait(from, "the snapshot", |e| matches!(e, ChatEvent::Snapshot { .. }));
        let ChatEvent::Snapshot { snapshot } = env.event else { panic!("not a Snapshot") };
        *snapshot
    }

    /// The conversation's first refusal of `what` at or after `from`, which the test asked for: its reason.
    pub fn refused(&mut self, from: usize, what: &str) -> String {
        let (at, env) = self.chat_wait_at(from, what, |e| matches!(e, ChatEvent::Refused { what: w, .. } if w == what));
        self.asked_for(at);
        let ChatEvent::Refused { reason, .. } = env.event else { panic!("not a Refused") };
        reason
    }

    /// The test wanted the refusal or the failure at `seen[at]`, so `finish` does not complain of it.
    pub fn asked_for(&mut self, at: usize) {
        self.refusals.insert(at);
    }

    /// The backend's own config dir: `pending.json`, `chat-info.json` and the rest.
    pub fn config_path(&self) -> PathBuf {
        self.config.path().to_path_buf()
    }

    /// The conversation's first `TurnEnded` at or after `from`.
    pub fn turn_end(&mut self, from: usize) -> Ended {
        let (at, env) = self.chat_wait_at(from, "the turn's end", |e| matches!(e, ChatEvent::TurnEnded { .. }));
        let ChatEvent::TurnEnded { ok, interrupted, .. } = env.event else { panic!("not a TurnEnded") };
        Ended { ok, interrupted, host: env.host, at }
    }

    /// Notes the process group the conversation's CLI runs in now; it must be empty once the test ends. OpenCode's sessions
    /// have none of their own but one service, which is the user's to end: its process then.
    pub fn note_group(&mut self) -> i32 {
        if let Some(opencode) = &self.opencode {
            return opencode.pid();
        }
        let pgid = self.backend.pgid(&self.session()).unwrap_or_else(|| panic!("{}: no CLI runs for {}", self.name, self.session()));
        if self.groups.insert(pgid) {
            crate::live_sandbox::record("groups", &[pgid.to_string()]);
        }
        pgid
    }

    /// Opens the conversation's transcript as `view` and follows its deltas until `done` accepts it.
    pub fn transcript(&mut self, view: u64, what: &str, done: impl Fn(&Transcript) -> bool) -> Transcript {
        let from = self.mark();
        self.send(Command::OpenTranscript { view, session: self.session(), branch: None });
        let failed = |e: &Event| matches!(e, Event::Failed { what, .. } if what.contains("transcript"));
        let at = self.wait(from, "the transcript", |e| matches!(e, Event::Transcript { view: v, .. } if *v == view) || failed(e));
        let Event::Transcript { transcript, .. } = self.seen[at].clone() else {
            panic!("opening the transcript failed: {:?}", self.seen[at])
        };
        let mut transcript = transcript;
        let mut next = at + 1;
        while !done(&transcript) {
            let at = self.wait(next, what, |e| matches!(e, Event::TranscriptDelta { view: v, .. } if *v == view));
            let Event::TranscriptDelta { delta, .. } = &self.seen[at] else { panic!("not a delta") };
            transcript.turns.truncate(usize::try_from(delta.from).unwrap_or(usize::MAX));
            transcript.turns.extend(delta.turns.iter().cloned());
            if let Some(title) = &delta.title {
                transcript.title.clone_from(title);
            }
            next = at + 1;
        }
        self.send(Command::CloseTranscript { view });
        transcript
    }

    /// `session`'s turns as a window opening it gets them.
    pub fn opened(&mut self, view: u64, session: &SessionId) -> Vec<Turn> {
        let from = self.mark();
        self.send(Command::OpenTranscript { view, session: session.clone(), branch: None });
        let at = self.wait(from, "the opened transcript", |e| matches!(e, Event::Transcript { view: v, .. } if *v == view));
        let Event::Transcript { transcript, .. } = self.seen[at].clone() else { panic!("not a Transcript") };
        self.send(Command::CloseTranscript { view });
        transcript.turns
    }

    /// Forks `session` at message `at` and returns the fork's id.
    pub fn fork(&mut self, session: &SessionId, at: String) -> SessionId {
        let from = self.mark();
        self.send(Command::Fork { session: session.clone(), at_message: at, ask: 7 });
        let at = self.wait(from, "the fork", |e| matches!(e, Event::Forked { ask: 7, .. }));
        let Event::Forked { made, .. } = self.seen[at].clone() else { panic!("not a Forked") };
        let fork = made.unwrap_or_else(|e| panic!("the fork failed: {e}"));
        crate::live_sandbox::record("sessions", &[fork.to_string()]);
        fork
    }

    /// A window's live fold of everything the conversation streamed: each prompt as it was sent, each chat event.
    pub fn live(&self) -> LiveTurn {
        let mut live = LiveTurn::new();
        for (at, event) in self.seen.iter().enumerate() {
            for sent in self.sends.iter().filter(|s| s.at == at) {
                live.sent(sent.prompt.clone(), sent.text.clone(), Vec::new(), false);
            }
            if let Event::Chat(env) = event
                && self.named(&env.session)
            {
                live.apply(&env.event);
            }
        }
        live
    }

    /// Quits the backend, then checks every group the conversation ran in is empty and no process names its ids. OpenCode's
    /// service ends as the rig goes, which fails the test when it does not.
    pub fn finish(mut self) {
        self.drain();
        let complaint = |(at, e): &(usize, &Event)| match e {
            Event::Failed { .. } => true,
            Event::Chat(env) => {
                matches!(env.event, ChatEvent::Failure { .. } | ChatEvent::Refused { .. } | ChatEvent::CloseRefused { .. })
                    && !self.refusals.contains(at)
            }
            _ => false,
        };
        let complaints: Vec<&Event> = self.seen.iter().enumerate().filter(complaint).map(|(_, e)| e).collect();
        assert!(complaints.is_empty(), "{}: the backend reported failures: {complaints:#?}", self.name);
        self.backend.shutdown();
        for pgid in &self.groups {
            assert!(wait_group_gone(*pgid, timing::HOST_END), "{}: process group {pgid} outlived the quit", self.name);
        }
        let mut left = Vec::new();
        let gone = timing::poll_until(timing::HOST_END, || {
            left = self.ids.iter().flat_map(|id| naming(id.as_str())).collect();
            left.is_empty()
        });
        assert!(gone, "{}: processes still name the test's sessions: {left:#?}", self.name);
        eprintln!("live: {} ({}) passed in {:.1}s", self.name, self.provider.as_str(), self.started.elapsed().as_secs_f64());
    }
}

/// Every process whose command line names `id` (`pgrep -lf`): a `claude --resume <id>`, or anything agy started for it.
pub fn naming(id: &str) -> Vec<String> {
    let out = std::process::Command::new("pgrep").args(["-lf", id]).output().unwrap_or_else(|e| panic!("pgrep: {e}"));
    String::from_utf8_lossy(&out.stdout).lines().map(str::to_owned).collect()
}
