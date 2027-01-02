//! A local desktop and independent, machine-scoped daemon connections.
mod cache;
mod clock;
mod find;
mod replay;
mod supervisor;
pub use supervisor::{ConnectionSupervisor, DaemonBackend};

use crate::{Backend, Command, DataPaths, Event, Waker, transport::Connection, util::lock};
use ccm_domain::{
    CloseDecision, MachineConfig, MachineErrorKind, MachineId, MachineSnapshot, MachineStatus, SessionId, archive,
    backend::{chat::PromptId, wire::*},
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Debug)]
pub struct ConnectError {
    pub kind: MachineErrorKind,
    pub message: String,
}
impl ConnectError {
    fn incompatible(message: String) -> Self {
        Self { kind: MachineErrorKind::Incompatible, message }
    }
}
impl From<String> for ConnectError {
    fn from(message: String) -> Self {
        Self { kind: MachineErrorKind::Unreachable, message }
    }
}

pub trait TransportConnector: Send + Sync {
    fn connect(&self, config: &MachineConfig) -> Result<Connection, ConnectError>;
}
impl<F> TransportConnector for F
where
    F: Fn(&MachineConfig) -> Result<Connection, ConnectError> + Send + Sync,
{
    fn connect(&self, config: &MachineConfig) -> Result<Connection, ConnectError> {
        self(config)
    }
}

#[derive(Clone)]
pub struct Timing {
    pub now: crate::hosts::Clock,
    pub delay: Arc<dyn Fn(u32) -> Duration + Send + Sync>,
    pub probe_timeout: Duration,
}
impl Default for Timing {
    fn default() -> Self {
        Self {
            now: Arc::new(crate::util::now_ms),
            delay: Arc::new(|attempt| {
                let ms = [500, 1000, 2000, 5000, 15000][attempt.saturating_sub(1).min(4) as usize];
                let scale = 90 + u64::from(uuid::Uuid::new_v4().as_bytes()[0]) % 21;
                Duration::from_millis((ms * scale / 100).min(15000))
            }),
            probe_timeout: Duration::from_secs(3),
        }
    }
}

pub struct MultiBackend {
    local: Arc<DaemonBackend>,
    remotes: Vec<Arc<DaemonBackend>>,
    pending: Mutex<Vec<Event>>,
    wakers: Arc<Mutex<Vec<Waker>>>,
    cache: cache::Cache,
    finds: Mutex<find::Searches>,
    offset: crate::real::OffsetAt,
    clock: crate::hosts::Clock,
    _wake_watch: std::sync::mpsc::Sender<()>,
}

fn scoped(machine: &MachineId, operation: Option<Operation>, mut event: Event) -> Event {
    if let Event::Transcript { transcript, .. } = &mut event {
        transcript.machine.clone_from(machine);
    }
    if *machine == MachineId::Local || matches!(event, Event::Machine(_)) {
        event
    } else {
        Event::MachineEvent { machine: machine.clone(), operation, payload: Box::new(WireEvent(event)) }
    }
}

impl MultiBackend {
    pub fn new(local: DaemonBackend, cache_dir: PathBuf, connector: Arc<dyn TransportConnector>) -> Result<Self, String> {
        Self::with_timing(local, cache_dir, connector, Timing::default(), crate::real::os_offset_at())
    }
    pub fn with_timing(
        local: DaemonBackend,
        cache_dir: PathBuf,
        connector: Arc<dyn TransportConnector>,
        timing: Timing,
        offset: crate::real::OffsetAt,
    ) -> Result<Self, String> {
        let local = Arc::new(local);
        let config = crate::persist::ConfigStore::new(local.paths().config_dir.join("config.json")).peek();
        let cache = cache::Cache::new(cache_dir)?;
        let mut pending = Vec::new();
        let mut remotes = Vec::new();
        let mut pins = std::collections::BTreeSet::new();
        let mut targets = std::collections::BTreeSet::new();
        for remote in config.device.machines.into_iter().filter(|m| m.enabled) {
            if !targets.insert(remote.ssh_target.clone()) || remote.id.as_ref().is_some_and(|id| !pins.insert(id.to_ascii_lowercase())) {
                continue;
            }
            let snapshot = cache.load(&remote, &mut pending);
            remotes.push(Arc::new(DaemonBackend::remote(&local, remote, connector.clone(), timing.clone(), snapshot)?));
        }
        let wakers = Arc::default();
        let (wake_watch, stop) = std::sync::mpsc::channel();
        let watched = std::iter::once(&local).chain(&remotes).map(Arc::downgrade).collect();
        clock::watch_wake(watched, timing.now.clone(), stop).map_err(|e| e.to_string())?;
        Ok(Self {
            local,
            remotes,
            pending: Mutex::new(pending),
            cache,
            finds: Mutex::new(find::Searches::new(Arc::clone(&wakers))?),
            wakers,
            offset,
            clock: timing.now,
            _wake_watch: wake_watch,
        })
    }

    fn all(&self) -> impl Iterator<Item = &Arc<DaemonBackend>> {
        std::iter::once(&self.local).chain(&self.remotes)
    }
    fn daemon(&self, machine: &MachineId) -> Option<&Arc<DaemonBackend>> {
        self.all().find(|d| d.snapshot().id.as_ref() == Some(machine))
    }
    pub fn local(&self) -> &DaemonBackend {
        &self.local
    }
    pub fn machines(&self) -> Vec<MachineSnapshot> {
        self.all().map(|d| d.snapshot()).collect()
    }
    pub fn wake(&self) {
        for d in self.all() {
            d.probe_now();
        }
    }
    /// After the Mac slept: restarts each offline remote's grace from now and probes every connection.
    pub fn woke(&self) {
        let now = self.now_ms();
        for d in self.all() {
            d.woke(now);
        }
    }
    pub fn probe_now(&self, machine: &MachineId) {
        if let Some(d) = self.daemon(machine) {
            d.probe_now();
        }
    }
    pub fn chat(&self, key: &ccm_domain::SessionKey, window: String, command: ccm_domain::backend::ChatCommand) {
        self.send_to(&key.machine, Command::Chat { session: key.id.clone(), window, command });
    }
    pub fn viewed_on(&self, id: &MachineId) -> BTreeMap<SessionId, i64> {
        self.daemon(id).map(|d| clock::localize_marks(d.clock_offset_ms(), d.viewed())).unwrap_or_default()
    }
    pub fn ack_on(&self, key: &ccm_domain::SessionKey, prompts: &[PromptId]) {
        if let Some(d) = self.daemon(&key.machine) {
            d.ack_returned(&key.id, prompts);
        }
    }
    fn notify(&self) {
        let wakers = lock(&self.wakers).clone();
        for wake in wakers {
            wake();
        }
    }
}

impl Backend for MultiBackend {
    fn send(&self, command: Command) {
        if matches!(command, Command::WindowFocused { .. }) {
            self.wake();
        }
        match command {
            Command::GlobalFind { query, page } => {
                lock(&self.finds).start(self, query, page);
                self.notify();
            }
            Command::WindowOpened { .. }
            | Command::WindowClosed { .. }
            | Command::WindowFocused { .. }
            | Command::WindowBlurred { .. }
            | Command::WindowListening { .. }
            | Command::LoadSessions => {
                for d in self.all() {
                    d.send(command.clone());
                }
            }
            _ => self.send_to(&MachineId::Local, command),
        }
    }
    fn send_to(&self, machine: &MachineId, command: Command) {
        if let Command::WindowShows { key, .. } = &command {
            for d in self.all().filter(|d| d.snapshot().id.as_ref() != Some(machine)) {
                d.send(Command::WindowShows { key: key.clone(), session: None });
            }
        }
        if matches!(
            command,
            Command::ReadAttachment { .. }
                | Command::SaveDevice(_)
                | Command::PinMachine { .. }
                | Command::Todo { .. }
                | Command::LoadTodos
                | Command::Projects(_)
                | Command::Automations(_)
        ) {
            self.local.send(command);
        } else if let Some(d) = self.daemon(machine) {
            d.send(command);
        } else {
            lock(&self.pending).push(scoped(machine, None, Event::Failed { what: "machine".into(), error: "unknown machine".into() }));
            self.notify();
        }
    }
    fn drain(&self) -> Vec<Event> {
        let mut out = std::mem::take(&mut *lock(&self.pending));
        let mut finds = lock(&self.finds);
        for daemon in self.all() {
            let events = daemon.drain_with_operations();
            let machine = daemon.snapshot().id;
            let offset = daemon.clock_offset_ms();
            for (op, mut event) in events {
                let Some(id) = &machine else {
                    if matches!(event, Event::Machine(_)) {
                        out.push(event);
                    }
                    continue;
                };
                if let Event::MachineFind { request_id, result } = event {
                    finds.reply(id, daemon, request_id, result);
                    continue;
                }
                // Cached rows are already on this Mac's clock, so a replay is never converted twice.
                match &mut event {
                    Event::Sessions(rows) => clock::localize_rows(id, offset, rows),
                    Event::Meta { doc, .. } => archive::shift(doc, offset.saturating_neg()),
                    Event::Activity(hosts) => {
                        for host in hosts {
                            host.waiting_since_ms = host.waiting_since_ms.map(|ms| ms.saturating_sub(offset));
                        }
                    }
                    Event::Transcript { transcript, .. } => clock::localize_turns(offset, &mut transcript.turns),
                    Event::TranscriptDelta { delta, .. } => clock::localize_turns(offset, &mut delta.turns),
                    _ => {}
                }
                self.cache.observe(id, &event, self.now_ms());
                out.push(scoped(id, op, event));
            }
        }
        finds.finish(|id| self.daemon(id).and_then(|d| d.generation()), std::time::Instant::now(), &mut out);
        out
    }
    fn add_waker(&self, waker: Waker) {
        lock(&self.wakers).push(waker.clone());
        for d in self.all() {
            d.add_waker(waker.clone());
        }
    }
    fn guard(&self, window: Option<&str>) -> CloseDecision {
        self.local.guard(window)
    }
    fn now_ms(&self) -> i64 {
        (self.clock)()
    }
    fn utc_offset_min(&self, at_ms: i64) -> i32 {
        crate::real::offset_at_instant(at_ms.div_euclid(1000), &*self.offset)
    }
    fn paths(&self) -> &DataPaths {
        self.local.paths()
    }
    fn viewed(&self) -> BTreeMap<SessionId, i64> {
        self.local.viewed()
    }
    fn take_viewed_update(&self) -> Option<BTreeMap<SessionId, i64>> {
        self.local.take_viewed_update()
    }
    fn initial_documents_queued(&self) -> bool {
        true
    }
    fn shutdown(&self) {
        self.detach()
    }
    fn detach(&self) {
        for daemon in self.all() {
            daemon.detach();
        }
        self.cache.flush();
    }
    fn stop_sessions(&self, sessions: &[SessionId]) -> Result<(), String> {
        self.local.stop_sessions(sessions)
    }
    fn ack_returned(&self, session: &SessionId, prompts: &[PromptId]) {
        self.local.ack_returned(session, prompts)
    }
    fn ack_returned_on(&self, machine: &MachineId, session: &SessionId, prompts: &[PromptId]) {
        self.ack_on(&ccm_domain::SessionKey { machine: machine.clone(), id: session.clone() }, prompts);
    }
    fn take_remote_viewed(&self) -> Vec<(MachineId, BTreeMap<SessionId, i64>)> {
        self.remotes
            .iter()
            .filter_map(|d| Some((d.snapshot().id?, clock::localize_marks(d.clock_offset_ms(), d.take_viewed_update()?))))
            .collect()
    }
    fn retry_machine(&self, machine: &MachineId) {
        self.probe_now(machine);
    }
}
