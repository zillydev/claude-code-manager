//! One conversation on a real CLI through `RealBackend`: the lane's folders as the roots, a scratch working folder and a
//! config dir of its own, every event kept in order with when it was drained, and every wait for an event itself
//! (drained after the waker), bounded by `timing::REAL_CLI_EVENT`.

mod files;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::Instant;

use ccm_core::Backend;
use ccm_core::persist::{ConfigDir, Opener, RecordingOpener};
use ccm_core::process::wait_group_gone;
use ccm_core::real::lanes::{self, Lanes};
use ccm_core::real::{LoginPath, RealBackend, RealConfig};
use ccm_core::timing;
use ccm_domain::backend::chat::{ChatCommand, ChatEnvelope, ChatEvent, ChatSnapshot, PromptId};
use ccm_domain::backend::transcript::Transcript;
use ccm_domain::machines::host::LiveTurn;
use ccm_domain::{Command, Event, Provider, SessionId};

pub const MAIN: &str = "main#1";

/// The lanes this run's wrapper claimed, fail-closed: a bare `cargo test -- --ignored` stops here rather than touch the
/// user's own `~/.claude` or `~/.gemini`.
fn lanes() -> Lanes {
    lanes::claimed().unwrap_or_else(|reason| panic!("real-lane: {reason}"))
}

/// `$CCM_REAL_RUN`, where the wrapper reads the groups and sessions to check once every test is done: a run that could
/// not record them never starts.
fn run_dir() -> PathBuf {
    std::env::var_os("CCM_REAL_RUN")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| panic!("real-lane: CCM_REAL_RUN names no folder: run client/scripts/real-lane-tests.sh (make smoke-real-core)"))
}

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
    /// Every process group a host of the conversation ran in.
    groups: BTreeSet<i32>,
    pub claude_dir: PathBuf,
    pub agy_home: PathBuf,
    pub cwd: PathBuf,
    run: PathBuf,
    name: &'static str,
    started: Instant,
    _scratch: tempfile::TempDir,
    config: tempfile::TempDir,
}

impl Rig {
    /// A backend over the lanes, with a window open and listening, and a new `provider` conversation in a scratch folder
    /// inside that provider's sandbox.
    pub fn new(name: &'static str, provider: Provider) -> Rig {
        let (lanes, run) = (lanes(), run_dir());
        let sandbox = lanes.of(provider);
        let scratch = tempfile::Builder::new().prefix("ccm-integ-").tempdir_in(sandbox).unwrap_or_else(|e| panic!("scratch: {e}"));
        let cwd = scratch.path().canonicalize().unwrap_or_else(|e| panic!("canonicalize: {e}"));
        assert!(
            lanes::inside(sandbox, &cwd),
            "real-lane: the scratch folder {} is not inside the lane {}",
            cwd.display(),
            sandbox.display()
        );
        let (claude_dir, agy_home) = (lanes.claude.clone(), lanes.agy_home.clone());
        let config = tempfile::tempdir().unwrap_or_else(|e| panic!("config dir: {e}"));
        let path = std::env::var("PATH").ok();
        let cfg = RealConfig {
            claude_root: claude_dir.clone(),
            claude_config_dir: Some(claude_dir.clone()),
            agy_root: lanes.agy_store(),
            agy_home: Ok(agy_home.clone()),
            config_dir: ConfigDir::new(config.path()),
            cache_dir: None,
            claude_binary: None,
            home: std::env::var_os("HOME").map(PathBuf::from),
            login_path: Arc::new(LoginPath::fixed(path)),
            opener: Arc::new(RecordingOpener::new()) as Arc<dyn Opener>,
            dev_build: false,
            local_offset: Arc::new(|_| 0),
            clock: ccm_core::real::wall_clock(),
            poll_interval: Some(ccm_core::timing::DISCOVERY_POLL),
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
            groups: BTreeSet::new(),
            claude_dir,
            agy_home,
            cwd,
            run,
            name,
            started: Instant::now(),
            _scratch: scratch,
            config,
        };
        rig.send(Command::WindowOpened { key: MAIN.into(), window_number: Some(1) });
        rig.send(Command::WindowListening { key: MAIN.into() });
        rig.send(Command::NewSession { provider, cwd: rig.cwd.display().to_string() });
        let at = rig.wait(0, "the new session", |e| matches!(e, Event::SessionCreated { .. }));
        let Event::SessionCreated { session, .. } = &rig.seen[at] else { panic!("not a SessionCreated") };
        let session = session.clone();
        rig.learn(session);
        rig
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

    fn learn(&mut self, id: SessionId) {
        self.record("sessions", id.as_str());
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
        self.send(Command::Chat { session: self.session(), window: MAIN.into(), command });
    }

    pub fn prompt(&mut self, text: &str) -> PromptId {
        let prompt = PromptId(uuid::Uuid::new_v4().to_string());
        let at = self.mark();
        self.sends.push(Sent { at, prompt: prompt.clone(), text: text.to_owned(), when: Instant::now() });
        self.chat(ChatCommand::Send { prompt: prompt.clone(), text: text.into(), images: Vec::new() });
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

    /// The backend's own config dir: `pending.json`, `chat-info.rune.json` and the rest.
    pub fn config_path(&self) -> PathBuf {
        self.config.path().to_path_buf()
    }

    /// The conversation's first `TurnEnded` at or after `from`.
    pub fn turn_end(&mut self, from: usize) -> Ended {
        let (at, env) = self.chat_wait_at(from, "the turn's end", |e| matches!(e, ChatEvent::TurnEnded { .. }));
        let ChatEvent::TurnEnded { ok, interrupted, .. } = env.event else { panic!("not a TurnEnded") };
        Ended { ok, interrupted, host: env.host, at }
    }

    /// Notes the process group the conversation's CLI runs in now; it must be empty once the test ends.
    pub fn note_group(&mut self) -> i32 {
        let pgid = self.backend.pgid(&self.session()).unwrap_or_else(|| panic!("{}: no CLI runs for {}", self.name, self.session()));
        if self.groups.insert(pgid) {
            self.record("groups", &pgid.to_string());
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

    /// A window's live fold of everything the conversation streamed: each prompt as it was sent, each chat event.
    pub fn live(&self) -> LiveTurn {
        let mut live = LiveTurn::new();
        for (at, event) in self.seen.iter().enumerate() {
            for sent in self.sends.iter().filter(|s| s.at == at) {
                live.sent(sent.prompt.clone(), sent.text.clone(), false);
            }
            if let Event::Chat(env) = event
                && self.named(&env.session)
            {
                live.apply(&env.event);
            }
        }
        live
    }

    /// Quits the backend, then checks every group the conversation ran in is empty and no process names its ids.
    pub fn finish(mut self) {
        self.drain();
        let complaint = |e: &&Event| match e {
            Event::Failed { .. } => true,
            Event::Chat(env) => matches!(env.event, ChatEvent::Failure { .. } | ChatEvent::Refused { .. } | ChatEvent::CloseRefused { .. }),
            _ => false,
        };
        let complaints: Vec<&Event> = self.seen.iter().filter(complaint).collect();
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
        eprintln!("real-lane: {} ({}) passed in {:.1}s", self.name, self.provider.as_str(), self.started.elapsed().as_secs_f64());
    }
}

/// Every process whose command line names `id` (`pgrep -lf`): a `claude --resume <id>`, or anything agy started for it.
fn naming(id: &str) -> Vec<String> {
    let out = std::process::Command::new("pgrep").args(["-lf", id]).output().unwrap_or_else(|e| panic!("pgrep: {e}"));
    String::from_utf8_lossy(&out.stdout).lines().map(str::to_owned).collect()
}
