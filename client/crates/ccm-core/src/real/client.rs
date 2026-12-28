//! One subscription owns the view numbers, followers and private answers for a single connection.

use super::{HostEngine, shared::Runtime, views::Views, worker::Job};
use crate::{Command, Event, outbox::Outbox, util::lock};
use ccm_domain::backend::automations::LogAt;
use ccm_domain::backend::chat::ChatCommand;
use ccm_domain::backend::{AutomationsCommand, ProjectActionOutcome, ProjectsCommand};
use std::collections::BTreeMap;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

// The headless CLI sender owns nonce 1. Router checks the nonce independently of the label.
static NEXT_WINDOW: AtomicU64 = AtomicU64::new(2);

const NO_AUTOMATIONS: &str = "automations need a local connection from an app that knows them";

pub(super) struct Shared {
    pub(super) windows: std::sync::Mutex<super::watch::Windows>,
    pub(super) runtime: Arc<Runtime>,
    pub(super) outbox: Arc<Outbox>,
    pub(super) views: Arc<Views>,
    /// Where in an attempt's output each view waits for more.
    pub(super) logs: std::sync::Mutex<BTreeMap<u64, LogAt>>,
}

impl Deref for Shared {
    type Target = Runtime;
    fn deref(&self) -> &Runtime {
        &self.runtime
    }
}

impl Shared {
    pub(super) fn attached(&self) -> Vec<Arc<Shared>> {
        lock(&self.clients).iter().filter_map(|client| client.upgrade()).collect()
    }
}

pub struct EngineClient {
    shared: Arc<Shared>,
    id: u64,
    queued: Arc<std::sync::atomic::AtomicUsize>,
    local_preferences: bool,
    /// The desktop decodes `wire::AUTOMATIONS`.
    automations: bool,
    windows: BTreeMap<String, String>,
    jobs: std::sync::mpsc::Sender<Job>,
}

impl HostEngine {
    pub fn attach(&self, id: u64) -> EngineClient {
        let runtime = self.shared.runtime.clone();
        let outbox = Arc::new(Outbox::default());
        outbox.add_waker(runtime.wake.clone());
        let shared = Arc::new(Shared { runtime, windows: Default::default(), views: Arc::default(), logs: Default::default(), outbox });
        lock(&shared.clients).push(Arc::downgrade(&shared));
        EngineClient {
            queued: Default::default(),
            shared,
            local_preferences: false,
            automations: false,
            id,
            windows: BTreeMap::new(),
            jobs: self.jobs.clone(),
        }
    }
}

impl EngineClient {
    pub fn drain(&self) -> Vec<Event> {
        self.shared.outbox.drain()
    }

    fn local_key(&self, remote: &str) -> Option<&str> {
        self.windows.iter().find(|(_, v)| *v == remote).map(|(k, _)| k.as_str())
    }

    pub fn localize(&self, event: &mut Event) -> bool {
        match event {
            Event::Settings(config) if !self.local_preferences => config.device = Default::default(),
            Event::Automations(_) | Event::AutomationAction { .. } | Event::AutomationRuns(_) | Event::AutomationLog(_)
                if !self.works_automations() =>
            {
                return false;
            }
            Event::Sessions(rows) if !self.works_automations() => rows.iter_mut().for_each(|row| row.automation = None),
            Event::ProjectAction { outcome: outcome @ ProjectActionOutcome::AutomationEnabled, .. } if !self.works_automations() => {
                let error = "This automation is enabled. Pause it with ccm automation pause, then archive it.".to_owned();
                *outcome = ProjectActionOutcome::Failed { error };
            }
            // Another machine's desktop works by folder: this registry is for the one beside it.
            Event::Projects(_) if !self.local_preferences => return false,
            Event::Activity(list) => {
                for a in list {
                    a.window = a.window.as_ref().and_then(|w| self.local_key(w)).map(str::to_owned);
                }
            }
            Event::OpenSession { window: Some(w), .. } => {
                let Some(key) = self.local_key(w) else { return false };
                *w = key.to_owned();
            }
            _ => {}
        }
        true
    }

    /// Automations are worked only from the desktop on their own machine, and only by one that knows them.
    fn works_automations(&self) -> bool {
        self.local_preferences && self.automations
    }

    pub fn use_automations(&mut self) {
        self.automations = true;
    }

    pub fn use_local_preferences(&mut self) {
        self.local_preferences = true;
    }

    /// The desktop never says where its transcripts are scrolled (`wire::READ_AT_BOTTOM`), so focus reads them.
    pub fn read_on_focus(&mut self) {
        lock(&self.shared.windows).reads_on_focus = true;
    }

    pub fn primary_window(&self) -> Option<String> {
        self.windows
            .iter()
            .find(|(key, _)| key.starts_with("main#"))
            .or_else(|| self.windows.first_key_value())
            .map(|(_, remote)| remote.clone())
    }

    pub fn has_window(&self, key: &str) -> bool {
        self.windows.contains_key(key)
    }

    pub fn send(&mut self, command: Command) {
        self.enqueue(command, None);
    }

    pub fn received(&mut self, command: Command, bytes: usize) -> bool {
        let cost = bytes.max(crate::transport::framing::MAX_MESSAGE / 256);
        if self
            .queued
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(cost).filter(|sum| *sum <= crate::transport::framing::MAX_MESSAGE)
            })
            .is_err()
        {
            return false;
        }
        self.enqueue(command, Some(Charge(self.queued.clone(), cost)));
        true
    }
    fn enqueue(&mut self, mut command: Command, charge: Option<Charge>) {
        if let Command::Chat { session, command: ChatCommand::Send { .. }, .. } = &command {
            self.shared.prompted(session);
        }
        if let Command::Delete { sessions } = command {
            let reservation = self.shared.hosts.reserve_delete(sessions);
            self.jobs.send(Job::Delete(self.shared.clone(), reservation, self.shared.work(), charge)).ok();
            return;
        }
        let opened = matches!(command, Command::WindowOpened { .. });
        let closed = matches!(command, Command::WindowClosed { .. });
        match &mut command {
            Command::WindowOpened { key, .. }
            | Command::WindowClosed { key }
            | Command::WindowFocused { key }
            | Command::WindowBlurred { key }
            | Command::WindowListening { key }
            | Command::WindowShows { key, .. }
            | Command::WindowReading { key, .. }
            | Command::ClaimHosts { key, .. }
            | Command::Chat { window: key, .. } => {
                if opened {
                    self.windows
                        .entry(key.clone())
                        .or_insert_with(|| format!("{}:{}#{}", self.id, key, NEXT_WINDOW.fetch_add(1, Ordering::Relaxed)));
                }
                let remote = self.windows.get(key).cloned().unwrap_or_default();
                if closed {
                    self.windows.remove(key);
                }
                *key = remote;
                if closed {
                    self.shared.hosts.handle(command.clone());
                }
            }
            Command::SaveSettings(config) => {
                command = if self.local_preferences {
                    Command::SaveDevice(std::mem::take(&mut config.device))
                } else {
                    Command::SaveSessions(std::mem::take(&mut config.sessions))
                };
            }
            Command::SaveDevice(_) | Command::PinMachine { .. } | Command::ReadAttachment { .. } if !self.local_preferences => {
                return self.shared.failed("device preferences", "requires a local connection");
            }
            Command::Projects(command) if !self.local_preferences => {
                return self.shared.push([command.refusal("requires a local connection")]);
            }
            Command::Projects(ProjectsCommand::Act { ask, action }) if action.needs_automations() && !self.works_automations() => {
                let command = ProjectsCommand::Act { ask: *ask, action: action.clone() };
                return self.shared.push([command.refusal(NO_AUTOMATIONS)]);
            }
            Command::Automations(command) if !self.works_automations() => return self.shared.push(command.refusal(NO_AUTOMATIONS)),
            Command::LoadSessions
            | Command::OpenTranscript { .. }
            | Command::CloseTranscript { .. }
            | Command::GlobalFind { .. }
            | Command::ListDirs { .. }
            | Command::FindOnMachine { .. }
            | Command::ReadAttachment { .. }
            | Command::ReadImage { .. }
            | Command::ReadTurnImage { .. }
            | Command::MessagePreviews { .. }
            | Command::Lineage { .. }
            | Command::Projects(_)
            | Command::Automations(_)
            | Command::Fork { .. }
            | Command::RegenerateTitle { .. } => {
                let work = matches!(
                    command,
                    Command::Fork { .. }
                        | Command::RegenerateTitle { .. }
                        | Command::Projects(_)
                        | Command::Automations(AutomationsCommand::Act { .. })
                )
                .then(|| self.shared.work());
                self.jobs.send(Job::Client(self.shared.clone(), Box::new(command), work, charge)).ok();
                return;
            }
            _ => {}
        }
        if matches!(command, Command::Chat { .. }) {
            self.shared.hosts.handle_for(command, Some(self.id));
        } else {
            self.shared.handle(command);
        }
    }

    pub fn restore(&mut self, view: u64, session: ccm_domain::SessionId, branch: Option<String>) {
        self.send(Command::OpenTranscript { view, session: session.clone(), branch });
        self.send(Command::Chat { session, window: String::new(), command: ChatCommand::Snapshot });
    }
}

impl Drop for EngineClient {
    fn drop(&mut self) {
        let client = Arc::downgrade(&self.shared);
        lock(&self.shared.clients).retain(|w| !w.ptr_eq(&client));
        self.shared.views.close_all();
        for key in std::mem::take(&mut self.windows).into_values() {
            self.shared.hosts.handle(Command::WindowClosed { key: key.clone() });
            self.shared.handle(Command::WindowClosed { key });
        }
    }
}

// Keep the input charged while the worker holds the command, including mutations surviving disconnect.
pub(super) struct Charge(Arc<std::sync::atomic::AtomicUsize>, usize);
impl Drop for Charge {
    fn drop(&mut self) {
        self.0.fetch_sub(self.1, Ordering::Relaxed);
    }
}
