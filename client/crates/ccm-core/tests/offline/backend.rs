//! `RealBackend` end to end over temp folders: both roots, the config dir and an in-memory discovery cache named
//! explicitly, `ccm-replay` as both CLIs (through the binary settings: a `/bin/sh` wrapper each, Claude's replaying the
//! test's trace, agy's `acp-session` and the models agy 1.5.23 listed), a fixed login PATH (the shell is never asked) and
//! a recording Zed opener. Every wait is for the event itself, through the backend's waker, bounded by a deadline a
//! passing run never reaches.

mod archive;
mod chat;
mod codex;
mod codex_title;
mod commands;
mod composer;
mod list;
mod live;
mod opencode;
mod probe;
mod projects;
mod retitle;
mod usage;
mod worker;

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use ccm_core::persist::{ConfigDir, ConfigStore, Opener, RecordingOpener};
use ccm_core::real::{LoginEnv, RealBackend, RealConfig, agy_store};
use ccm_domain::backend::chat::{ChatCommand, ChatEnvelope, ChatEvent, PromptId, SendMode};
use ccm_domain::backend::settings::Config;
use ccm_domain::{Command, Event, Provider, SessionId, SessionRow, SessionState};
use claude_code_manager_core::store::opencode::testkit::home as opencode_home;

use crate::cli::{agy_models, agy_trace, claude_trace, replay, replay_script, script};
use crate::store::{line, text_reply, user};
use crate::{MAIN, NEVER};

/// A backend over temp folders and every event it sent.
pub struct Rig {
    pub backend: RealBackend,
    wakes: mpsc::Receiver<()>,
    pub seen: Vec<Event>,
    /// Where the next `until` starts looking: just after the event the last one found.
    cursor: usize,
    pub opener: Arc<RecordingOpener>,
    /// Symlinks resolved, so paths match what discovery and the watcher report.
    pub dir: PathBuf,
    _tmp: tempfile::TempDir,
}

/// Where a rig's folders live.
pub struct Dirs {
    pub claude: PathBuf,
    pub agy_home: PathBuf,
    /// `CODEX_HOME`: Codex's rollouts, read only.
    pub codex_root: PathBuf,
    pub config: PathBuf,
    pub work: PathBuf,
    /// The CLI wrappers.
    pub bin: PathBuf,
}

impl Dirs {
    fn under(dir: &Path) -> Dirs {
        let at = |name: &str| dir.join(name);
        Dirs {
            claude: at("claude"),
            agy_home: at("agy-home"),
            codex_root: at("codex"),
            config: at("config"),
            work: at("work"),
            bin: at("bin"),
        }
    }
}

/// `bin/claude`, replaying `trace` with `flags` ahead of the CLI's own arguments.
pub fn claude(dirs: &Dirs, trace: &str, flags: &[String]) -> PathBuf {
    replay_script(&dirs.bin.join("claude"), &claude_trace(trace), flags)
}

/// The lines Claude writes for a turn of `prompt` answered `reply`, under `turn-reply`'s recorded session id: a replay's
/// `--append` swaps it for the live one.
pub fn turn_lines(prompt: &str, reply: &str) -> String {
    let recorded = crate::claude::recording("turn-reply").session();
    line(user(prompt), recorded.as_str(), 1, None, 1) + &line(text_reply("msg_1", reply), recorded.as_str(), 2, Some(1), 2)
}

impl Rig {
    /// A backend whose Claude replays `turn-reply`, with default settings.
    pub fn new() -> Rig {
        Rig::with(|_, _| {})
    }

    /// A backend whose Claude replays `trace`.
    pub fn replaying(trace: &str) -> Rig {
        Rig::with(|dirs, config| config.claude_binary = Some(claude(dirs, trace, &[])))
    }

    /// `new`, with `prepare` given the folders (to seed sessions or settings) and the config before the backend starts.
    pub fn with(prepare: impl FnOnce(&Dirs, &mut RealConfig)) -> Rig {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
        let dir = tmp.path().canonicalize().unwrap_or_else(|e| panic!("canonicalize: {e}"));
        let dirs = Dirs::under(&dir);
        for d in [&dirs.claude, &dirs.agy_home, &dirs.codex_root, &dirs.config, &dirs.work, &dirs.bin] {
            std::fs::create_dir_all(d).unwrap_or_else(|e| panic!("{}: {e}", d.display()));
        }
        let agy = format!("[ \"$1\" = models ] && exec cat '{}'\nexec '{}' '{}' \"$@\"", agy_models(), replay(), agy_trace("acp-session"));
        let mut settings = Config::default();
        settings.sessions.agy.binary_path = script(&dirs.bin.join("agy"), &agy).display().to_string();
        let codex = crate::cli::codex_replay(&dirs.bin.join("codex"), &crate::cli::codex_trace("model-list-0.175.0"), &[Vec::new()]);
        settings.sessions.codex.binary_path = codex.display().to_string();
        let opencode = script(&dirs.bin.join("opencode"), "echo 'the test starts no service' >&2; exit 1");
        settings.sessions.opencode.binary_path = opencode.display().to_string();
        ConfigStore::new(dirs.config.join("config.json")).save(settings).unwrap_or_else(|e| panic!("settings: {e}"));
        let opener = Arc::new(RecordingOpener::new());
        let mut config = RealConfig {
            claude_root: dirs.claude.clone(),
            claude_config_dir: Some(dirs.claude.clone()),
            agy_root: agy_store(&dirs.agy_home),
            codex_root: dirs.codex_root.clone(),
            opencode: Some(opencode_home(&dir.join("opencode"))),
            agy_home: Ok(dirs.agy_home.clone()),
            config_dir: ConfigDir::new(&dirs.config),
            cache_dir: None,
            open_cache: None,
            claude_binary: Some(claude(&dirs, "turn-reply", &[])),
            home: Some(dir.clone()),
            login_env: Arc::new(LoginEnv::with_path(None)),
            opener: Arc::clone(&opener) as Arc<dyn Opener>,
            dev_build: false,
            local_offset: Arc::new(|_| 0),
            clock: ccm_core::real::wall_clock(),
            poll_interval: Some(ccm_core::timing::DISCOVERY_POLL),
            shims: None,
            live: None,
        };
        prepare(&dirs, &mut config);
        let backend = RealBackend::new(config).unwrap_or_else(|e| panic!("backend: {e}"));
        let (tx, wakes) = mpsc::channel();
        backend.add_waker(Arc::new(move || {
            tx.send(()).ok();
        }));
        Rig { backend, wakes, seen: Vec::new(), cursor: 0, opener, dir, _tmp: tmp }
    }

    pub fn dirs(&self) -> Dirs {
        Dirs::under(&self.dir)
    }

    pub fn send(&self, command: Command) {
        self.backend.send(command);
    }

    /// Opens window `key`, listening for links.
    pub fn window(&self, key: &str) {
        self.send(Command::WindowOpened { key: key.into(), window_number: Some(42) });
        self.send(Command::WindowListening { key: key.into() });
    }

    /// Every event sent so far, the ones queued now included.
    pub fn drain(&mut self) -> &[Event] {
        self.seen.extend(self.backend.drain());
        &self.seen
    }

    /// Where `rewind` takes the next `until` back to: just after every event sent so far.
    pub fn mark(&mut self) -> usize {
        self.drain().len()
    }

    /// Makes the next `until` look from `mark` on, for an event another thread may have sent before the one a wait since
    /// then found (the poller's list ahead of a command's own answer).
    pub fn rewind(&mut self, mark: usize) {
        self.cursor = mark;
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
            if self.wakes.recv_timeout(NEVER).is_err() {
                panic!("no {what}; saw {:#?}", &self.seen[from..]);
            }
        }
    }

    /// Waits for `session`'s first chat event from now on that `done` accepts.
    pub fn chat_until(&mut self, session: &SessionId, what: &str, done: impl Fn(&ChatEvent) -> bool) -> ChatEnvelope {
        let Event::Chat(envelope) = self.until(what, |e| matches!(e, Event::Chat(env) if env.session == *session && done(&env.event)))
        else {
            panic!("not a chat event")
        };
        envelope
    }

    /// A new session in the work folder, as `NewSession` minted it, put on `provider` by `SetProvider`.
    pub fn new_session(&mut self, provider: Provider) -> SessionId {
        self.send(Command::NewSession { cwd: self.dirs().work.display().to_string(), ask: 1 });
        let session = match self.until("the new session", |e| matches!(e, Event::SessionCreated { .. })) {
            Event::SessionCreated { session, .. } => session,
            other => panic!("{other:?}"),
        };
        self.chat(&session, ChatCommand::SetProvider { provider });
        session
    }

    pub fn chat(&self, session: &SessionId, command: ChatCommand) {
        self.send(Command::Chat { session: session.clone(), window: MAIN.into(), command });
    }

    pub fn prompt(&self, session: &SessionId, text: &str) -> PromptId {
        let prompt = PromptId(uuid::Uuid::new_v4().to_string());
        self.chat(session, ChatCommand::Send { prompt: prompt.clone(), text: text.into(), images: Vec::new(), mode: SendMode::Queue });
        prompt
    }

    /// `session`'s chat events so far, in order.
    pub fn chats(&mut self, session: &SessionId) -> Vec<ChatEvent> {
        self.drain();
        let of = |e: &Event| if let Event::Chat(env) = e { (env.session == *session).then(|| env.event.clone()) } else { None };
        self.seen.iter().filter_map(of).collect()
    }

    /// The text `session`'s deltas streamed so far.
    pub fn streamed(&mut self, session: &SessionId) -> String {
        self.chats(session).into_iter().filter_map(|e| if let ChatEvent::Delta { text, .. } = e { Some(text) } else { None }).collect()
    }

    /// Waits until the newest `Activity` says `session`'s host is in `state`, however long ago it was sent.
    pub fn host_state(&mut self, session: &SessionId, state: SessionState) {
        loop {
            self.drain();
            let newest = self.seen.iter().rev().find_map(|e| if let Event::Activity(list) = e { Some(list) } else { None });
            if newest.is_some_and(|list| list.iter().any(|a| a.session == *session && a.state == state)) {
                return;
            }
            if self.wakes.recv_timeout(NEVER).is_err() {
                panic!("{session} never reached {state:?}");
            }
        }
    }

    /// Waits for a `Sessions` that `done` accepts.
    pub fn sessions_until(&mut self, what: &str, done: impl Fn(&[SessionRow]) -> bool) -> Vec<SessionRow> {
        match self.until(what, |e| matches!(e, Event::Sessions(rows) if done(rows))) {
            Event::Sessions(rows) => rows,
            other => panic!("{other:?}"),
        }
    }
}

pub fn failed(event: &Event, what: &str) -> bool {
    matches!(event, Event::Failed { what: w, .. } if w == what)
}
