//! Remote machines for a `TestApp`: each a `RealBackend` over a store of its own, behind one `Backend` that scopes its
//! events as `MultiBackend` does (`Event::Machine`, `Event::MachineEvent`, rows and transcripts stamped with the
//! machine) and refuses commands while the machine is offline, so remote views run headless on the real engine.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use ccm_core::persist::{ComposerStore, ConfigDir, MetaStore, ParentsStore, RecordingOpener};
use ccm_core::real::{AGY_HOME_REFUSAL, LoginEnv, RealBackend, RealConfig, agy_store};
use ccm_core::{Backend, Command, DataPaths, Event, Waker};
use ccm_domain::backend::chat::{HostPhase, PromptId};
use ccm_domain::backend::meta::MetaDoc;
use ccm_domain::backend::projects::ProjectActionOutcome;
use ccm_domain::backend::wire::{ARCHIVE, CLAIM_HOSTS, DRAFT_ATTACHMENTS, FORK_TAGS, OPENCODE, PROMPT_STASH, WireEvent};
use ccm_domain::backend::{AutomationsCommand, ComposerCommand, MetaCommand, SessionActivity};
use ccm_domain::{CloseDecision, MachineConfig, MachineId, MachineSnapshot, MachineStatus, Provider, SessionId, SessionState, archive};

use super::fixtures::clone_session;

/// A remote machine a `Seed` adds: its sessions, folders and whether it answers.
#[derive(Clone)]
pub struct Remote {
    pub label: &'static str,
    sessions: Vec<RemoteSession>,
    folders: Vec<(&'static str, Option<&'static str>)>,
    online: bool,
    drafts: Vec<(usize, &'static str)>,
    capabilities: Vec<String>,
}

#[derive(Clone)]
struct RemoteSession {
    template: &'static str,
    project: &'static str,
    alias: &'static str,
    ago_ms: i64,
    state: Option<SessionState>,
    /// The place of the session that spawned it.
    parent: Option<usize>,
    tags: Vec<String>,
}

impl Remote {
    pub fn new(label: &'static str) -> Remote {
        let capabilities = vec![PROMPT_STASH.to_owned(), DRAFT_ATTACHMENTS.to_owned(), CLAIM_HOSTS.to_owned(), FORK_TAGS.to_owned()];
        Remote { label, sessions: Vec::new(), folders: Vec::new(), online: true, drafts: Vec::new(), capabilities }
    }

    /// A session in `~/my/Dev/<project>`, named `alias`, whose newest turn was `ago_ms` before the clock's start.
    pub fn session(mut self, project: &'static str, alias: &'static str, ago_ms: i64) -> Remote {
        let template = "inbox/store";
        self.sessions.push(RemoteSession { template, project, alias, ago_ms, state: None, parent: None, tags: Vec::new() });
        self
    }

    /// The last session added, with a live host in `state`.
    pub fn live(mut self, state: SessionState) -> Remote {
        if let Some(last) = self.sessions.last_mut() {
            last.state = Some(state);
        }
        self
    }

    /// The last session added, spawned by the `at`th.
    pub fn spawned_by(mut self, at: usize) -> Remote {
        if let Some(last) = self.sessions.last_mut() {
            last.parent = Some(at);
        }
        self
    }

    /// The last session added, tagged `tag`.
    pub fn tagged(mut self, tag: &str) -> Remote {
        if let Some(last) = self.sessions.last_mut() {
            last.tags.push(tag.to_owned());
        }
        self
    }

    /// A folder `~/my/Dev/<name>`, a git checkout on `branch` when one is given.
    pub fn folder(mut self, name: &'static str, branch: Option<&'static str>) -> Remote {
        self.folders.push((name, branch));
        self
    }

    /// A stored draft for its `at`th session.
    pub fn draft(mut self, at: usize, text: &'static str) -> Remote {
        self.drafts.push((at, text));
        self
    }

    /// Its daemon archives sessions: its `Welcome` offers `session_archive`, which one that does not say cannot.
    pub fn archives(mut self) -> Remote {
        self.capabilities.push(ARCHIVE.to_owned());
        self
    }

    /// Its daemon predates Prompt Stash, and so drafts' images: its `Welcome` offers neither.
    pub fn without_stash(mut self) -> Remote {
        self.capabilities.retain(|c| c != PROMPT_STASH && c != DRAFT_ATTACHMENTS);
        self
    }

    /// Its daemon leaves a fork's tags to the desktop: its `Welcome` offers no `fork_tags`.
    pub fn without_fork_tags(mut self) -> Remote {
        self.capabilities.retain(|c| c != FORK_TAGS);
        self
    }

    pub fn offline(mut self) -> Remote {
        self.online = false;
        self
    }

    /// The settings entry that configures it.
    pub fn config(&self) -> MachineConfig {
        MachineConfig { id: Some(uuid(self.label)), label: self.label.into(), ssh_target: self.label.into(), ccm_path: None, enabled: true }
    }

    pub fn id(&self) -> MachineId {
        MachineId::Remote(uuid(self.label))
    }
}

/// A stable id per label.
fn uuid(label: &str) -> String {
    let n = label.bytes().fold(0u64, |h, b| h.wrapping_mul(131).wrapping_add(u64::from(b)));
    format!("00000000-0000-4000-8000-{:012x}", n & 0xffff_ffff_ffff)
}

struct Machine {
    id: MachineId,
    label: String,
    home: String,
    backend: Arc<RealBackend>,
    online: Mutex<bool>,
    capabilities: Vec<String>,
    /// The connection died without the app knowing yet: what is sent is lost, and so is every answer still on its way.
    severed: Mutex<bool>,
    activity: Vec<SessionActivity>,
    ids: Vec<SessionId>,
}

/// This Mac and the remotes, as the app sees them.
pub struct Fleet {
    local: Arc<RealBackend>,
    machines: Vec<Machine>,
    pending: Mutex<Vec<Event>>,
    wakers: Mutex<Vec<Waker>>,
    /// This Mac's events of one kind kept back (`Seed::late_list`, `Seed::late_meta`), as while the first is still being read.
    late: Mutex<Option<(Kind, Vec<Event>)>>,
    acts_held: Mutex<bool>,
    /// How many of This Mac's `Prepared` answers are still to be lost (`lose_prepared`).
    unprepared: Mutex<usize>,
    /// What This Mac's daemon said it offers (`local_offers`).
    offered: Mutex<Option<Vec<String>>>,
    /// Every command sent to a machine by name, or to This Mac by none, in order.
    pub sent: Mutex<Vec<(MachineId, Command)>>,
    _dirs: Vec<tempfile::TempDir>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Picks the events `Fleet::hold` keeps back.
pub type Kind = fn(&Event) -> bool;

impl Fleet {
    pub fn new(local: Arc<RealBackend>, remotes: &[Remote], now_ms: i64, clock: Arc<dyn Fn() -> i64 + Send + Sync>) -> Arc<Fleet> {
        let mut dirs = Vec::new();
        let mut machines = Vec::new();
        for remote in remotes {
            let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
            let root = dir.path().canonicalize().unwrap_or_else(|e| panic!("{e}"));
            machines.push(machine(remote, &root, now_ms, Arc::clone(&clock)));
            dirs.push(dir);
        }
        let fleet = Arc::new(Fleet {
            local,
            machines,
            pending: Mutex::new(Vec::new()),
            wakers: Mutex::new(Vec::new()),
            late: Mutex::new(None),
            acts_held: Mutex::new(false),
            unprepared: Mutex::new(0),
            offered: Mutex::new(None),
            sent: Mutex::new(Vec::new()),
            _dirs: dirs,
        });
        for m in &fleet.machines {
            lock(&fleet.pending).push(Event::Machine(fleet.snapshot(m)));
            for command in [Command::LoadSessions, Command::Meta(MetaCommand::Load), Command::Composer(ComposerCommand::Load)] {
                m.backend.send(command);
            }
            if !m.activity.is_empty() {
                lock(&fleet.pending).push(scoped(&m.id, Event::Activity(m.activity.clone())));
            }
        }
        fleet
    }

    /// `event` as if This Mac's daemon sent it.
    pub fn push_local(&self, event: Event) {
        lock(&self.pending).push(event);
        self.wake();
    }

    /// From now on the test answers This Mac's automation actions as its scheduler would, with `push_local`.
    pub fn hold_automation_acts(&self) {
        *lock(&self.acts_held) = true;
    }

    /// The connection drops after This Mac's daemon makes the next workspace and before it says so, as its supervisor
    /// reports an ask it lost.
    pub fn lose_prepared(&self) {
        *lock(&self.unprepared) += 1;
    }

    /// Keeps This Mac's events of `kind` back from now on.
    pub fn hold(&self, kind: Kind) {
        *lock(&self.late) = Some((kind, Vec::new()));
    }

    /// The events kept back arrive, and later ones as they come.
    pub fn release(&self) {
        lock(&self.pending).extend(lock(&self.late).take().map(|(_, kept)| kept).unwrap_or_default());
        self.wake();
    }

    fn snapshot(&self, m: &Machine) -> MachineSnapshot {
        let status = if *lock(&m.online) {
            let (home, capabilities) = (m.home.clone(), m.capabilities.clone());
            MachineStatus::Connected { rtt_ms: 24, build_id: "test".into(), home, os: "linux".into(), clock_offset_ms: 0, capabilities }
        } else {
            MachineStatus::Offline { last_seen_ms: None, reason: "ssh: connect to host: Operation timed out".into() }
        };
        MachineSnapshot { id: Some(m.id.clone()), label: m.label.clone(), status, home: Some(m.home.clone()), last_seen_ms: None }
    }

    /// Takes `label` offline or brings it back, as its supervisor would report.
    /// Takes `label` offline or brings it back, as its supervisor would report. Going offline loses whatever answers
    /// were still on their way; coming back reattaches (`Reattached`, then `Connected`), and the daemon sends its
    /// authoritative documents again, as `Attach` does.
    pub fn set_online(&self, label: &str, online: bool) {
        let Some(m) = self.machines.iter().find(|m| m.label == label) else { panic!("no remote {label}") };
        *lock(&m.online) = online;
        if online {
            *lock(&m.severed) = false;
            let _lost = m.backend.drain();
            lock(&self.pending).push(scoped(&m.id, Event::Reattached { epoch_changed: false }));
        } else {
            *lock(&m.severed) = true;
        }
        lock(&self.pending).push(Event::Machine(self.snapshot(m)));
        if online {
            for command in [Command::LoadSessions, Command::Meta(MetaCommand::Load), Command::Composer(ComposerCommand::Load)] {
                m.backend.send(command);
            }
            lock(&self.pending).push(scoped(&m.id, Event::Activity(m.activity.clone())));
        }
        self.wake();
    }

    /// This Mac's daemon connected, its `Welcome` offering `capabilities`, as its supervisor reports it.
    pub fn local_offers(&self, capabilities: &[&str]) {
        let capabilities: Vec<String> = capabilities.iter().map(|c| (*c).to_owned()).collect();
        *lock(&self.offered) = Some(capabilities.clone());
        let status = MachineStatus::Connected {
            rtt_ms: 1,
            build_id: "test".into(),
            home: String::new(),
            os: "macos".into(),
            clock_offset_ms: 0,
            capabilities,
        };
        let snapshot = MachineSnapshot { id: Some(MachineId::Local), label: "This Mac".into(), status, home: None, last_seen_ms: None };
        lock(&self.pending).push(Event::Machine(snapshot));
        self.wake();
    }

    /// This Mac's daemon connection came back, as its supervisor reports a reconnect.
    pub fn local_reattached(&self) {
        lock(&self.pending).push(Event::Reattached { epoch_changed: false });
        self.wake();
    }

    /// `label`'s supervisor reports `status`.
    pub fn report(&self, label: &str, status: MachineStatus) {
        let Some(m) = self.machines.iter().find(|m| m.label == label) else { panic!("no remote {label}") };
        lock(&self.pending).push(Event::Machine(MachineSnapshot { status, ..self.snapshot(m) }));
        self.wake();
    }

    /// `event` as if `label`'s daemon sent it.
    pub fn push(&self, label: &str, event: Event) {
        lock(&self.pending).push(scoped(&self.id_of(label), event));
        self.wake();
    }

    /// `label`'s connection dies before its supervisor notices: it still reads as connected, but commands sent now
    /// never arrive and answers on their way are lost, until `set_online` reports it.
    pub fn sever(&self, label: &str) {
        let Some(m) = self.machines.iter().find(|m| m.label == label) else { panic!("no remote {label}") };
        *lock(&m.severed) = true;
        let _lost = m.backend.drain();
    }

    /// The `at`th seeded session of remote `label`.
    pub fn session(&self, label: &str, at: usize) -> SessionId {
        let Some(m) = self.machines.iter().find(|m| m.label == label) else { panic!("no remote {label}") };
        m.ids[at].clone()
    }

    pub fn id_of(&self, label: &str) -> MachineId {
        let Some(m) = self.machines.iter().find(|m| m.label == label) else { panic!("no remote {label}") };
        m.id.clone()
    }

    /// Commands sent to `label` (`This Mac` for the local daemon).
    pub fn sent_to(&self, label: &str) -> Vec<Command> {
        let id = if label == "This Mac" { MachineId::Local } else { self.id_of(label) };
        lock(&self.sent).iter().filter(|(to, _)| *to == id).map(|(_, c)| c.clone()).collect()
    }

    fn wake(&self) {
        for wake in lock(&self.wakers).clone() {
            wake();
        }
    }
}

fn machine(remote: &Remote, root: &Path, now_ms: i64, clock: Arc<dyn Fn() -> i64 + Send + Sync>) -> Machine {
    let dev = root.join("my/Dev");
    let mut ids = Vec::new();
    let mut meta = MetaDoc::default();
    for (at, s) in remote.sessions.iter().enumerate() {
        let id = format!("{}-0000-4000-8000-{at:012x}", &uuid(remote.label)[24..32]);
        clone_session(s.template, root, &id, &dev.join(s.project), now_ms - s.ago_ms);
        let entry = meta.sessions.entry(id.clone()).or_default();
        (entry.alias, entry.tags) = (Some(s.alias.into()), s.tags.clone());
        ids.push(SessionId::new(id).unwrap_or_else(|e| panic!("{e}")));
    }
    for (name, branch) in &remote.folders {
        let dir = dev.join(name);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        if let Some(branch) = branch {
            std::fs::create_dir_all(dir.join(".git")).unwrap_or_else(|e| panic!("{e}"));
            std::fs::write(dir.join(".git/HEAD"), format!("ref: refs/heads/{branch}\n")).unwrap_or_else(|e| panic!("{e}"));
        }
    }
    let config = ConfigDir::new(root.join(".config/claude-code-manager"));
    std::fs::create_dir_all(config.path()).unwrap_or_else(|e| panic!("{e}"));
    MetaStore::new(config.meta_json()).save(&MetaDoc::default(), meta).unwrap_or_else(|e| panic!("{e}"));
    let spawned = remote.sessions.iter().zip(&ids).filter_map(|(s, id)| Some((id.as_str(), ids[s.parent?].as_str())));
    ParentsStore::new(config.spawn_parents_json()).record_many(spawned).unwrap_or_else(|e| panic!("{e}"));
    let composer = ComposerStore::new(config.composer_json());
    for (at, text) in &remote.drafts {
        let draft = ComposerCommand::SetDraft { key: ids[*at].to_string(), text: (*text).into(), attachments: Vec::new() };
        composer.apply(draft, now_ms).unwrap_or_else(|e| panic!("{e}"));
    }
    super::opencode::switch_off(root);
    let backend = RealBackend::new(RealConfig {
        claude_root: root.join("claude"),
        claude_config_dir: Some(root.join("claude")),
        agy_root: agy_store(&root.join("agy-home")),
        codex_root: root.join("codex"),
        opencode: Some(super::opencode::home_in(root)),
        agy_home: Err(AGY_HOME_REFUSAL.to_owned()),
        config_dir: config,
        cache_dir: None,
        open_cache: None,
        claude_binary: Some(root.join("no-claude")),
        home: Some(root.to_owned()),
        login_env: Arc::new(LoginEnv::fixed(Vec::new())),
        opener: Arc::new(RecordingOpener::new()),
        dev_build: false,
        local_offset: Arc::new(|_| 0),
        clock,
        poll_interval: None,
        shims: None,
        live: None,
    })
    .unwrap_or_else(|e| panic!("remote backend: {e}"));
    let live = remote.sessions.iter().zip(&ids).filter_map(|(s, id)| Some((s.state?, id)));
    let activity = live
        .map(|(state, id)| SessionActivity { waiting_since_ms: None, session: id.clone(), state, phase: HostPhase::Live, window: None })
        .collect();
    Machine {
        id: remote.id(),
        label: remote.label.into(),
        home: root.display().to_string(),
        backend: Arc::new(backend),
        online: Mutex::new(remote.online),
        capabilities: remote.capabilities.clone(),
        severed: Mutex::new(false),
        activity,
        ids,
    }
}

fn scoped(machine: &MachineId, mut event: Event) -> Event {
    match &mut event {
        Event::Sessions(rows) => rows.iter_mut().for_each(|r| r.machine = machine.clone()),
        Event::Transcript { transcript, .. } => transcript.machine = machine.clone(),
        _ => {}
    }
    Event::MachineEvent { machine: machine.clone(), operation: None, payload: Box::new(WireEvent(event)) }
}

impl Backend for Fleet {
    fn send(&self, command: Command) {
        let fanned = matches!(
            command,
            Command::LoadSessions
                | Command::WindowOpened { .. }
                | Command::WindowClosed { .. }
                | Command::WindowFocused { .. }
                | Command::WindowBlurred { .. }
                | Command::WindowListening { .. }
        );
        if fanned {
            for m in self.machines.iter().filter(|m| *lock(&m.online)) {
                m.backend.send(command.clone());
            }
        }
        lock(&self.sent).push((MachineId::Local, command.clone()));
        if *lock(&self.acts_held) && matches!(command, Command::Automations(AutomationsCommand::Act { .. })) {
            return;
        }
        self.local.send(command);
    }

    fn send_to(&self, machine: &MachineId, command: Command) {
        lock(&self.sent).push((machine.clone(), command.clone()));
        let Some(m) = self.machines.iter().find(|m| m.id == *machine) else { return self.local.send(command) };
        if *lock(&m.severed) && *lock(&m.online) {
            return;
        }
        if *lock(&m.online) {
            // As the machine's supervisor does for a daemon that cannot decode it.
            if let Command::Meta(MetaCommand::SetArchived { at_ms, .. }) = &command
                && !m.capabilities.iter().any(|c| c == ARCHIVE)
            {
                if at_ms.is_some() {
                    let error = archive::older(&m.label);
                    lock(&self.pending).push(scoped(machine, Event::Failed { what: archive::FAILURE.into(), error }));
                    self.wake();
                }
                return m.backend.send(Command::Meta(MetaCommand::Load));
            }
            return m.backend.send(command);
        }
        let refused = match command {
            Command::ListDirs { path } => Event::DirListing { path, listing: Err("disconnected".into()) },
            _ => Event::Failed { what: "daemon".into(), error: "disconnected".into() },
        };
        lock(&self.pending).push(scoped(machine, refused));
        self.wake();
    }

    fn drain(&self) -> Vec<Event> {
        let mut out = std::mem::take(&mut *lock(&self.pending));
        let mut local = self.local.drain();
        // One that does not offer OpenCode never answers for it.
        if lock(&self.offered).as_ref().is_some_and(|offers| !offers.iter().any(|c| c == OPENCODE)) {
            local.retain(|e| !matches!(e, Event::Usage { provider: Provider::OpenCode, .. }));
        }
        if let Some((kind, late)) = lock(&self.late).as_mut() {
            late.extend(local.extract_if(.., |e| kind(e)));
        }
        for event in &mut local {
            let mut left = lock(&self.unprepared);
            if let Event::ProjectAction { outcome: outcome @ ProjectActionOutcome::Prepared { .. }, .. } = event
                && *left > 0
            {
                *left -= 1;
                *outcome = ProjectActionOutcome::Failed { error: "The connection was lost before an answer.".into() };
            }
        }
        out.extend(local);
        for m in &self.machines {
            let lost = *lock(&m.severed);
            for event in m.backend.drain().into_iter().filter(|_| !lost) {
                let event = match event {
                    Event::Activity(mut list) => {
                        list.extend(m.activity.iter().cloned());
                        Event::Activity(list)
                    }
                    event => event,
                };
                out.push(scoped(&m.id, event));
            }
        }
        out
    }

    fn add_waker(&self, waker: Waker) {
        lock(&self.wakers).push(waker.clone());
        self.local.add_waker(waker.clone());
        for m in &self.machines {
            m.backend.add_waker(waker.clone());
        }
    }

    fn guard(&self, window: Option<&str>) -> CloseDecision {
        self.local.guard(window)
    }
    fn now_ms(&self) -> i64 {
        self.local.now_ms()
    }
    fn utc_offset_min(&self, at_ms: i64) -> i32 {
        self.local.utc_offset_min(at_ms)
    }
    fn paths(&self) -> &DataPaths {
        self.local.paths()
    }
    fn shutdown(&self) {
        for m in &self.machines {
            m.backend.shutdown();
        }
        self.local.shutdown();
    }
    fn detach(&self) {}
    fn stop_sessions(&self, sessions: &[SessionId]) -> Result<(), String> {
        Backend::stop_sessions(&*self.local, sessions)
    }
    fn viewed(&self) -> BTreeMap<SessionId, i64> {
        Backend::viewed(&*self.local)
    }
    fn ack_returned(&self, session: &SessionId, prompts: &[PromptId]) {
        self.local.ack_returned(session, prompts);
    }
    fn retry_machine(&self, machine: &MachineId) {
        lock(&self.sent).push((machine.clone(), Command::LoadSessions));
    }
}
