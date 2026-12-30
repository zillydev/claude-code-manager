//! `ccm_core::hosts`: the host manager over a scripted `DriverFactory` (every event one the test sends), and end to end
//! over the real `Clis` against `ccm-replay` playing recorded traces. Every wait is for the event itself, bounded by a
//! deadline a passing run never reaches.

mod agy;
mod agy_steer;
mod agy_steps;
mod agy_tasks;
mod background;
mod disk_sync;
mod e2e_agy;
mod e2e_claude;
mod kept;
mod launch;
mod lifecycle;
mod locks;
mod notes;
mod opencode;
mod probe;
mod queue;
mod script;
mod shim;
mod unborn;
mod usage;
mod windows;

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use ccm_core::agy::steps::conversation_db;
use ccm_core::driver::DriverFactory;
use ccm_core::hosts::{HostStores, Hosts, Launch};
use ccm_core::persist::{InfoStore, PendingStore, ReturnedStore};
use ccm_domain::backend::chat::{
    ChatCommand, ChatEnvelope, ChatEvent, ChatInfo, ChatSnapshot, ModelChoice, PromptId, ReturnedPrompt, SendMode,
};
use ccm_domain::session::{LineageRefs, Provider, SessionId, SessionRow, SessionState};
use ccm_domain::{Command, Event};
use claude_code_manager_core::store::opencode::testkit::home as opencode_home;

use crate::{MAIN, NEVER};

pub const OTHER: &str = "window#2";

/// What a test changes in the launch, given the temp folder.
type Edit = dyn FnOnce(&mut Launch, &Path);

/// A host manager and every event it sent, over temp folders.
pub struct Harness {
    pub hosts: Hosts,
    /// Each pass's events arrive as one batch, as the backend's sink hands them on: a test never sees half a pass.
    events: mpsc::Receiver<Vec<Event>>,
    pub seen: Vec<Event>,
    /// Where the next `until` starts looking: just after the event the last one found.
    cursor: usize,
    pub returned: ReturnedStore,
    pub pending: PendingStore,
    pub dir: tempfile::TempDir,
    /// agy's store under the launch's `agy_home`.
    agy_root: PathBuf,
}

impl Harness {
    /// Hosts over `factory`, launching from temp folders.
    pub fn new(factory: Arc<dyn DriverFactory>) -> Harness {
        Harness::build(factory, None)
    }

    /// `new`, with `edit` given the launch and the temp folder last.
    pub fn with(factory: Arc<dyn DriverFactory>, edit: impl FnOnce(&mut Launch, &Path) + 'static) -> Harness {
        Harness::build(factory, Some(Box::new(edit)))
    }

    fn build(factory: Arc<dyn DriverFactory>, edit: Option<Box<Edit>>) -> Harness {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
        for sub in ["claude", "agy", "work"] {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap_or_else(|e| panic!("{sub}: {e}"));
        }
        let mut launch = Launch {
            claude_root: dir.path().join("claude"),
            agy_home: dir.path().join("agy"),
            home: Some(dir.path().join("home")),
            opencode_home: Some(opencode_home(&dir.path().join("opencode"))),
            ..Launch::default()
        };
        if let Some(edit) = edit {
            edit(&mut launch, dir.path());
        }
        let agy_root = launch.agy_root();
        let (tx, events) = mpsc::channel();
        let sink = Arc::new(move |batch: Vec<Event>| drop(tx.send(batch)));
        let returned = ReturnedStore::new(dir.path().join("returned.json"));
        let pending = PendingStore::new(dir.path().join("pending.json"));
        let stores = HostStores {
            pending: Arc::new(pending.clone()),
            infos: Arc::new(InfoStore::new(dir.path().join("chat-info.json"))),
            ..HostStores::returning(Arc::new(returned.clone()))
        };
        let hosts = Hosts::new(factory, launch, sink, stores);
        Harness { hosts, events, seen: Vec::new(), cursor: 0, returned, pending, dir, agy_root }
    }

    pub fn work(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    /// Opens window `key`, listening for links.
    pub fn window(&mut self, key: &str) {
        self.cmd(Command::WindowOpened { key: key.into(), window_number: Some(7) });
        self.cmd(Command::WindowListening { key: key.into() });
    }

    pub fn cmd(&mut self, command: Command) {
        assert_eq!(self.hosts.handle(command), None, "a hosts command");
    }

    /// `session`'s Agy conversation database.
    pub fn agy_db(&self, session: &SessionId) -> PathBuf {
        conversation_db(&self.agy_root, session.as_str())
    }

    /// A session discovery listed, in the temp work folder: an Agy one with the (empty) database it was listed from.
    pub fn session(&mut self, provider: Provider) -> SessionId {
        let id = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap_or_else(|e| panic!("{e}"));
        if provider == Provider::Agy {
            let db = self.agy_db(&id);
            std::fs::create_dir_all(db.parent().unwrap_or_else(|| panic!("a folder"))).unwrap_or_else(|e| panic!("{e}"));
            std::fs::write(&db, "").unwrap_or_else(|e| panic!("{e}"));
        }
        self.hosts.learn(&[row(&id, provider, &self.work())]);
        id
    }

    /// A session `NewSession` minted in the temp work folder and `SetProvider` put on `provider`, from `MAIN`.
    pub fn minted(&mut self, provider: Provider) -> SessionId {
        self.cmd(Command::NewSession { cwd: path(&self.work()), ask: 1 });
        let Event::SessionCreated { session, .. } = self.until("the new session", |e| matches!(e, Event::SessionCreated { .. })) else {
            panic!("not a SessionCreated")
        };
        self.chat(&session, MAIN, ChatCommand::SetProvider { provider });
        session
    }

    pub fn chat(&mut self, session: &SessionId, window: &str, command: ChatCommand) {
        self.cmd(Command::Chat { session: session.clone(), window: window.into(), command });
    }

    pub fn send(&mut self, session: &SessionId, window: &str, text: &str) -> PromptId {
        self.send_as(session, window, text, SendMode::Queue)
    }

    /// ⌘Enter: a steer into the running turn.
    pub fn steer(&mut self, session: &SessionId, window: &str, text: &str) -> PromptId {
        self.send_as(session, window, text, SendMode::Steer)
    }

    pub fn send_as(&mut self, session: &SessionId, window: &str, text: &str, mode: SendMode) -> PromptId {
        let prompt = PromptId(uuid::Uuid::new_v4().to_string());
        self.chat(session, window, ChatCommand::Send { prompt: prompt.clone(), text: text.into(), images: Vec::new(), mode });
        prompt
    }

    /// Every event sent so far, the ones queued now included.
    pub fn drain(&mut self) -> &[Event] {
        while let Ok(batch) = self.events.try_recv() {
            self.seen.extend(batch);
        }
        &self.seen
    }

    /// Waits for the first event after the one the last `until` found that `done` accepts.
    pub fn until(&mut self, what: &str, done: impl Fn(&Event) -> bool) -> Event {
        let from = self.cursor;
        self.drain();
        loop {
            if let Some(at) = self.seen[self.cursor..].iter().position(&done) {
                self.cursor += at + 1;
                return self.seen[self.cursor - 1].clone();
            }
            self.cursor = self.seen.len();
            let Ok(batch) = self.events.recv_timeout(NEVER) else { panic!("no {what}; saw {:#?}", &self.seen[from..]) };
            self.seen.extend(batch);
        }
    }

    /// Waits for `session`'s first chat event from now on that `done` accepts.
    pub fn chat_until(&mut self, session: &SessionId, what: &str, done: impl Fn(&ChatEvent) -> bool) -> ChatEnvelope {
        let event = self.until(what, |e| matches!(e, Event::Chat(env) if env.session == *session && done(&env.event)));
        let Event::Chat(envelope) = event else { panic!("not a chat event") };
        envelope
    }

    /// `session`'s chat events so far, in order.
    pub fn chats(&mut self, session: &SessionId) -> Vec<ChatEvent> {
        self.drain();
        let of = |e: &Event| if let Event::Chat(env) = e { (env.session == *session).then(|| env.event.clone()) } else { None };
        self.seen.iter().filter_map(of).collect()
    }

    /// The texts of every `Returned` `session` heard so far.
    pub fn returned_texts(&mut self, session: &SessionId) -> Vec<String> {
        self.returned_prompts(session).into_iter().map(|r| r.text).collect()
    }

    /// Every prompt `session`'s `Returned`s handed back so far.
    pub fn returned_prompts(&mut self, session: &SessionId) -> Vec<ReturnedPrompt> {
        let back = self
            .chats(session)
            .into_iter()
            .filter_map(|e| if let ChatEvent::Returned { returned, .. } = e { Some(returned) } else { None });
        back.flatten().collect()
    }

    /// The refusals `session` heard so far: `(what, reason)`.
    pub fn refusals(&mut self, session: &SessionId) -> Vec<(String, String)> {
        let of = |e: ChatEvent| if let ChatEvent::Refused { what, reason } = e { Some((what, reason)) } else { None };
        self.chats(session).into_iter().filter_map(of).collect()
    }
}

pub fn row(id: &SessionId, provider: Provider, cwd: &Path) -> SessionRow {
    SessionRow {
        id: id.clone(),
        machine: Default::default(),
        title: String::new(),
        has_generated_title: false,
        project: String::new(),
        state: SessionState::Idle,
        provider,
        cwd: Some(cwd.display().to_string()),
        git_branch: None,
        file_path: String::new(),
        mtime_ms: 0,
        last_event_ms: None,
        latest_prompt: None,
        awaiting_input: false,
        open_asks: Vec::new(),
        total_tokens: 0,
        model: None,
        effort: None,
        spawned_by: None,
        automation: None,
        lineage: LineageRefs::default(),
    }
}

pub fn path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `s`'s snapshot, asked from `MAIN`.
pub fn snapshot(h: &mut Harness, s: &SessionId) -> ChatSnapshot {
    h.chat(s, MAIN, ChatCommand::Snapshot);
    let envelope = h.chat_until(s, "the snapshot", |e| matches!(e, ChatEvent::Snapshot { .. }));
    let ChatEvent::Snapshot { snapshot } = envelope.event else { panic!("not a snapshot") };
    *snapshot
}

pub fn claude_info() -> ChatInfo {
    let model =
        ModelChoice { id: "claude-opus-4-5".into(), label: "Opus 4.5".into(), efforts: vec!["high".into()], ..ModelChoice::default() };
    ChatInfo { provider: Provider::Claude, version: Some("2.1.332".into()), models: vec![model], ..ChatInfo::default() }
}
