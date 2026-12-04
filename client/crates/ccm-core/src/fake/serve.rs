//! How `FakeBackend` answers: the host manager takes its commands first (`Hosts::handle`), and the store answers the
//! rest. Both queue onto one outbox, always under the store's lock, so a view's `Transcript` always precedes its
//! deltas; locks are only ever taken hosts first, then store (the hosts' sink takes the store's), so nothing here
//! calls into the hosts while it holds the store.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use ccm_domain::backend::ChatCommand;
use ccm_domain::{Command, Event, SessionId};

use super::FakeBackend;
use super::data::ScenarioData;
use super::driver::FakeDriverFactory;
use super::store::{DeletePlan, Store};
use crate::Waker;
use crate::hosts::{Cli, EventSink, HostStores, Hosts, Launch, MemoryPrompts};
use crate::outbox::Outbox;
use crate::util::lock;

/// Where the fake's CLIs think home is: no such folder exists, so no session resumes a real file and no settle reads
/// a real agy database.
const FAKE_HOME: &str = "/fake/home";

/// What the backend and the hosts' sink share.
pub(super) struct Shared {
    outbox: Outbox,
    store: Mutex<Store>,
}

impl Shared {
    fn store(&self) -> MutexGuard<'_, Store> {
        lock(&self.store)
    }

    /// Runs `f` on the store, takes in the files' writes since, and queues what both produced, all under the lock.
    pub(super) fn with<R>(&self, f: impl FnOnce(&mut Store, &mut Vec<Event>) -> R) -> R {
        let mut store = self.store();
        let mut out = Vec::new();
        let result = f(&mut store, &mut out);
        store.follow(&mut out);
        if let Some(listed) = store.relisted() {
            out.push(listed);
        }
        if !out.is_empty() {
            self.outbox.push(out);
        }
        result
    }

    /// The hosts' sink: their events in order, then the deltas the writes behind them made, and the list again when a
    /// session's state changed.
    fn hosts_said(&self, batch: Vec<Event>) {
        self.with(|store, out| {
            for event in batch {
                store.heard(&event);
                out.push(event);
            }
        });
    }

    pub(super) fn add_waker(&self, waker: Waker) {
        self.outbox.add_waker(waker);
    }

    pub(super) fn drain(&self) -> Vec<Event> {
        self.outbox.drain()
    }
}

/// The store over `data` and the host manager over `factory`, sending to it, keeping prompts in `prompts` and reading
/// the time from `clock`. A new session's branch is the one `data` lists for its folder.
pub(super) fn wire(
    data: &ScenarioData,
    factory: &FakeDriverFactory,
    prompts: &MemoryPrompts,
    clock: &Arc<AtomicI64>,
) -> (Arc<Shared>, Hosts) {
    let shared = Arc::new(Shared { outbox: Outbox::default(), store: Mutex::new(Store::new(data, factory.disk())) });
    let to = Arc::clone(&shared);
    let sink: EventSink = Arc::new(move |batch| to.hosts_said(batch));
    let home = PathBuf::from(FAKE_HOME);
    let cli = |program: &str| Cli { program: program.into(), ..Cli::default() };
    let launch = Launch { claude: cli("claude"), agy: cli("agy"), claude_root: home.join(".claude"), agy_home: home, ..Launch::default() };
    let mut branches = std::collections::BTreeMap::new();
    for row in data.rows.iter().rev() {
        if let (Some(cwd), Some(branch)) = (&row.cwd, &row.git_branch) {
            branches.insert(PathBuf::from(cwd), branch.clone());
        }
    }
    let clock = Arc::clone(clock);
    let stores = HostStores {
        branch_of: Arc::new(move |cwd: &Path| branches.get(cwd).cloned()),
        clock: Arc::new(move || clock.load(Ordering::SeqCst)),
        ..HostStores::memory(prompts)
    };
    let hosts = Hosts::new(Arc::new(factory.clone()), launch, sink, stores);
    hosts.learn(&data.rows);
    (shared, hosts)
}

impl FakeBackend {
    /// Answers `command`: the hosts' commands through them, the rest from the store.
    pub(super) fn serve(&self, command: Command) {
        let Some(command) = self.hosts.handle(command) else { return };
        let shared = &self.shared;
        match command {
            Command::LoadSessions => shared.with(|s, out| {
                out.push(s.listed());
                out.push(s.tools());
                if !s.activity().is_empty() {
                    out.push(Event::Activity(s.activity().to_vec()));
                }
            }),
            Command::OpenTranscript { view, session, branch } => shared.with(|s, out| out.push(s.open(view, &session, branch.as_deref()))),
            Command::CloseTranscript { view } => shared.with(|s, _| s.close(view)),
            Command::GlobalFind { query, page } => shared.with(|s, out| out.push(s.find(&query, page))),
            Command::Meta(meta) => shared.with(|s, out| out.push(s.meta(meta))),
            Command::Composer(composer) => {
                let now = crate::Backend::now_ms(self);
                shared.with(|s, out| out.push(s.composer(composer, now)));
            }
            Command::MessagePreviews { session, messages } => match self.previews_error() {
                Some(error) => shared.with(|_, out| out.push(Event::Failed { what: "message previews".into(), error })),
                None => shared.with(|s, out| out.push(s.previews(&session, &messages))),
            },
            Command::Fork { session, at_message, ask } => self.fork(session, &at_message, ask),
            Command::Delete { sessions } => self.delete(&sessions),
            Command::Lineage { session } => shared.with(|s, out| out.push(s.lineage(&session))),
            Command::LoadSettings => shared.with(|s, out| out.extend([s.settings(), s.agy_program(Path::new(FAKE_HOME))])),
            Command::SaveSettings(config) => {
                shared.with(|s, out| out.extend([s.save_settings(config), s.agy_program(Path::new(FAKE_HOME))]));
            }
            Command::OpenInZed { dir } => {
                if let Err(error) = self.open_zed(&dir) {
                    shared.with(|_, out| out.push(Event::Failed { what: "open in zed".to_owned(), error }));
                }
            }
            Command::ReadImage { path } => shared.with(|s, out| out.push(s.read_image(path))),
            // `Hosts::handle` takes every one of these.
            Command::NewSession { .. }
            | Command::Chat { .. }
            | Command::WindowOpened { .. }
            | Command::WindowListening { .. }
            | Command::WindowClosed { .. }
            | Command::WindowFocused { .. }
            | Command::WindowShows { .. }
            | Command::OpenUrl { .. } => {}
        }
    }

    /// The fork is listed, and the hosts learn it, before `Forked` goes out.
    fn fork(&self, from: SessionId, at_message: &str, ask: u64) {
        match self.shared.with(|s, _| s.fork(&from, at_message)) {
            Ok(row) => {
                self.hosts.learn(std::slice::from_ref(&row));
                self.shared.with(|s, out| {
                    out.push(Event::Forked { from, ask, made: Ok(row.id) });
                    out.push(s.listed());
                });
            }
            Err(error) => self.shared.with(|_, out| out.push(Event::Forked { from, ask, made: Err(error) })),
        }
    }

    /// A busy session is refused; an idle host is closed (through its owner, as a window's Close) before its file goes.
    fn delete(&self, sessions: &[SessionId]) {
        let DeletePlan { go, refused } = self.shared.with(|s, _| s.delete_plan(sessions));
        for (session, owner) in &go {
            if let Some(window) = owner.clone() {
                self.hosts.handle(Command::Chat { session: session.clone(), window, command: ChatCommand::Close { force: false } });
            }
        }
        let ids: Vec<SessionId> = go.into_iter().map(|(s, _)| s).collect();
        self.shared.with(|s, out| {
            let sessions = s.delete(&ids);
            out.push(Event::Deleted { sessions, refused, warnings: Vec::new() });
            out.push(s.listed());
        });
    }
}
