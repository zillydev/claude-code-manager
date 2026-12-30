//! One subscription owns the view numbers, followers and private answers for a single connection.

use super::{HostEngine, shared::Runtime, views::Views, worker::Job};
use crate::{Command, Event, outbox::Outbox, util::lock};
use ccm_domain::backend::automations::LogAt;
use ccm_domain::backend::chat::{ChatCommand, ChatEnvelope, ChatEvent};
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::{AutomationsCommand, ProjectActionOutcome, ProjectsCommand};
use ccm_domain::{Provider, SessionId};
use std::collections::BTreeMap;
use std::ops::Deref;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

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
    /// The desktop decodes `wire::OPENCODE`.
    opencode: AtomicBool,
}

impl Deref for Shared {
    type Target = Runtime;
    fn deref(&self) -> &Runtime {
        &self.runtime
    }
}

impl Shared {
    pub(super) fn over(runtime: Arc<Runtime>, outbox: Arc<Outbox>, opencode: bool) -> Shared {
        Shared {
            windows: Default::default(),
            runtime,
            outbox,
            views: Arc::default(),
            logs: Default::default(),
            opencode: AtomicBool::new(opencode),
        }
    }

    pub(super) fn attached(&self) -> Vec<Arc<Shared>> {
        lock(&self.clients).iter().filter_map(|client| client.upgrade()).collect()
    }

    pub(super) fn decodes_opencode(&self) -> bool {
        self.opencode.load(Ordering::Relaxed)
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
        let shared = Arc::new(Shared::over(runtime, outbox, false));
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
        if !self.shared.decodes_opencode() {
            let db = self.shared.store.roots().opencode.as_ref().map(|home| home.db.as_path());
            if !without_opencode(event, db, |session| self.shared.hosts.provider(session)) {
                return false;
            }
        }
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
            Event::Todos(_) | Event::TodoResult { .. } | Event::Projects(_) if !self.local_preferences => return false,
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

    pub fn use_opencode(&mut self) {
        self.shared.opencode.store(true, Ordering::Relaxed);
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
        // An older desktop saves back what it was sent, which leaves OpenCode's settings out.
        if !self.shared.decodes_opencode()
            && let Command::SaveSettings(Config { sessions, .. }) | Command::SaveSessions(sessions) = &mut command
        {
            sessions.opencode = self.shared.config().sessions.opencode;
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
            Command::Todo { .. } | Command::LoadTodos if !self.local_preferences => {
                return self.shared.failed("todos", "requires a local connection");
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
            | Command::Todo { .. }
            | Command::LoadTodos
            | Command::Projects(_)
            | Command::Automations(_)
            | Command::Fork { .. }
            | Command::RegenerateTitle { .. } => {
                let work = matches!(
                    command,
                    Command::Fork { .. }
                        | Command::RegenerateTitle { .. }
                        | Command::Todo { .. }
                        | Command::LoadTodos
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

/// Leaves OpenCode, whose database is `db`, out of `event` for a desktop that can't decode its name; false when that leaves
/// nothing to send. Its transcripts are refused as they are opened.
fn without_opencode(event: &mut Event, db: Option<&Path>, provider: impl Fn(&SessionId) -> Option<Provider>) -> bool {
    const OPENCODE: Provider = Provider::OpenCode;
    let runs = |session: &SessionId| provider(session) == Some(OPENCODE);
    match event {
        Event::Sessions(rows) => rows.retain(|row| row.provider != OPENCODE),
        Event::Activity(list) => list.retain(|a| !runs(&a.session)),
        Event::Lineage { nodes, .. } => nodes.retain(|node| !runs(&node.session)),
        Event::FindResults(page) | Event::MachineFind { result: Ok(page), .. } => page.hits.retain(|hit| !runs(&hit.session)),
        Event::Settings(config) => {
            config.sessions.opencode = Default::default();
            // As such a desktop reads a provider it does not know.
            let ui = &mut config.device.ui;
            ui.default_provider = ui.default_provider.filter(|p| *p != OPENCODE);
            if ui.default_new_provider == OPENCODE {
                ui.default_new_provider = Provider::default();
            }
        }
        // It goes out under the id the session was minted with, which nothing knows once this names the CLI's own.
        Event::Chat(ChatEnvelope { event: ChatEvent::Info { info }, .. }) if info.provider == OPENCODE => return false,
        Event::Chat(envelope) => return !runs(&envelope.session),
        // Whatever could not be read there is told by its path.
        Event::Warnings(lines) => lines.retain(|line| db.is_none_or(|db| !line.contains(&*db.to_string_lossy()))),
        Event::MessagePreviews { session, .. } => return !runs(session),
        Event::SessionRekeyed { from, to } => return !runs(from) && !runs(to),
        Event::ProviderInfo { info } => return info.provider != OPENCODE,
        Event::Program { provider, .. } | Event::Usage { provider, .. } => return *provider != OPENCODE,
        _ => {}
    }
    true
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

#[cfg(test)]
mod tests {
    use super::*;
    use ccm_domain::backend::chat::ChatInfo;
    use ccm_domain::backend::find::{FindHit, FindPage};
    use ccm_domain::backend::wire::WireEvent;
    use ccm_domain::lineage::{LineageEdge, LineageNode};
    use ccm_domain::session::{LineageRefs, SessionRow, SessionState};
    use ccm_domain::usage::UsageUpdate;

    const OPENCODE: Provider = Provider::OpenCode;

    fn id(raw: &str) -> SessionId {
        SessionId::new(raw).unwrap()
    }

    fn row(raw: &str, provider: Provider) -> SessionRow {
        SessionRow {
            id: id(raw),
            machine: Default::default(),
            title: raw.into(),
            has_generated_title: false,
            project: String::new(),
            state: SessionState::Idle,
            provider,
            cwd: None,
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

    fn node(raw: &str) -> LineageNode {
        LineageNode { session: id(raw), parent: None, depth: 0, edge: LineageEdge::Root, branch_message: None, title: raw.into() }
    }

    fn hit(raw: &str) -> FindHit {
        FindHit {
            machine: Default::default(),
            session: id(raw),
            message_uuid: "m".into(),
            role: "user".into(),
            at_ms: None,
            snippet: raw.into(),
            ranges: Vec::new(),
            match_count: 0,
        }
    }

    /// `event` as an older desktop is sent it, the session `ses_1` running on OpenCode and any other on Claude.
    fn sent(mut event: Event) -> Option<Event> {
        let provider = |session: &SessionId| Some(if session.as_str() == "ses_1" { OPENCODE } else { Provider::Claude });
        without_opencode(&mut event, Some(Path::new("/data/opencode.db")), provider).then_some(event)
    }

    #[test]
    fn a_list_goes_on_to_an_older_desktop_without_its_opencode_sessions() {
        let rows = Event::Sessions(vec![row("ses_1", OPENCODE), row("c", Provider::Claude)]);
        assert_eq!(sent(rows), Some(Event::Sessions(vec![row("c", Provider::Claude)])));
        let tree = |nodes| Event::Lineage { session: id("c"), nodes };
        assert_eq!(sent(tree(vec![node("ses_1"), node("c")])), Some(tree(vec![node("c")])));
        let page = |hits| FindPage { hits, truncated: true, ..FindPage::default() };
        for found in [Event::FindResults, |page| Event::MachineFind { request_id: 1, result: Ok(page) }] {
            assert_eq!(sent(found(page(vec![hit("ses_1"), hit("c")]))), Some(found(page(vec![hit("c")]))));
        }
        let unread = ["/data/opencode.db/ses_1: no", "/p/c.jsonl: no", "/data/opencode.db is from an older OpenCode"];
        assert_eq!(sent(Event::Warnings(unread.map(str::to_owned).into())), Some(Event::Warnings(vec![unread[1].to_owned()])));
    }

    #[test]
    fn an_event_about_opencode_alone_never_reaches_an_older_desktop() {
        let info = |provider| ChatInfo { provider, ..ChatInfo::default() };
        let events = |provider: Provider, session: &str| {
            let chat = |event| Event::Chat(ChatEnvelope { session: id(session), host: 1, seq: 1, event });
            [
                Event::ProviderInfo { info: info(provider) },
                Event::Program { provider, found: Err("no".into()) },
                Event::Usage { provider, update: UsageUpdate::Missing },
                Event::MessagePreviews { session: id(session), previews: Vec::new() },
                Event::SessionRekeyed { from: id("minted"), to: id(session) },
                Event::SessionRekeyed { from: id(session), to: id("minted") },
                chat(ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None }),
                // The id it was minted under, once nothing knows it any more.
                Event::Chat(ChatEnvelope { session: id("minted"), host: 1, seq: 1, event: ChatEvent::Info { info: info(provider) } }),
            ]
        };
        for event in events(OPENCODE, "ses_1") {
            assert_eq!(sent(event.clone()), None, "{event:?}");
        }
        for event in events(Provider::Codex, "c") {
            assert_eq!(sent(event.clone()), Some(event));
        }
    }

    #[test]
    fn an_older_desktops_settings_name_no_opencode() {
        let mut config = Config::default();
        config.sessions.opencode.binary_path = "/opt/bin".into();
        config.sessions.codex.binary_path = "/opt/codex".into();
        (config.ui.default_provider, config.ui.default_new_provider) = (Some(OPENCODE), OPENCODE);
        let Some(event) = sent(Event::Settings(config)) else { panic!("settings are always sent") };
        let raw = serde_json::to_string(&WireEvent(event)).unwrap();
        assert!(!raw.contains("opencode") && raw.contains("/opt/codex"), "{raw}");
    }
}
