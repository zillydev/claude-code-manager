//! Connection-local routing and output backpressure. Only the writer thread touches a blocking write.
use super::queues::{Input, Output};
use crate::{config::OrchConfig, machine::ConnId};
use ccm_core::real::{EngineClient, HostEngine};
use ccm_domain::{
    Command, Event, SessionId,
    backend::{
        AutomationsCommand, ChatCommand, ChatEvent, ComposerCommand, MetaCommand, ProjectsCommand,
        wire::*,
    },
};
use std::collections::{BTreeMap, BTreeSet};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;

pub fn identity(cfg: &OrchConfig, engine: &HostEngine) -> Result<Welcome, String> {
    let path = cfg.state_dir.join("machine-id");
    let uuid = || ccm_core::hosts::new_prompt_id().0;
    let machine_id = match std::fs::read_to_string(&path) {
        Ok(id) => id,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let id = uuid();
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, &id)
                .and_then(|()| std::fs::rename(tmp, &path))
                .map_err(|e| e.to_string())?;
            id
        }
        Err(e) => return Err(e.to_string()),
    };
    Ok(Welcome {
        protocol: PROTOCOL,
        machine_id,
        daemon_epoch: uuid(),
        client_id: 0,
        home: cfg
            .home
            .as_deref()
            .unwrap_or_else(|| std::path::Path::new(""))
            .display()
            .to_string(),
        os: std::env::consts::OS.into(),
        build_id: cfg.build_id.clone(),
        server_now_ms: 0,
        capabilities: vec![
            "attach".into(),
            "barrier".into(),
            "list_dirs".into(),
            "machine_find".into(),
            "ack_returned".into(),
            "stop_sessions".into(),
            PROMPT_STASH.into(),
            DRAFT_ATTACHMENTS.into(),
            USAGE.into(),
            CLAIM_HOSTS.into(),
            FORK_TAGS.into(),
            MEDIA_SNAPSHOTS.into(),
            PROJECTS.into(),
            TODOS.into(),
            READ_AT_BOTTOM.into(),
            AUTOMATIONS.into(),
            OPENCODE.into(),
            CLOSE_IDLE.into(),
            CREATIONS.into(),
            ARCHIVE.into(),
        ],
        config_dir: engine.paths().config_dir.display().to_string(),
        status_file: engine.paths().status_file.display().to_string(),
    })
}

pub struct Peer {
    pub client: EngineClient,
    stopping: Option<(u64, BTreeSet<u64>)>,
    pub epoch: String,
    id: ConnId,
    pub reply: Output,
    pub input: Input,
    socket: UnixStream,
    pub home: BTreeSet<SessionId>,
    requests: BTreeMap<(SessionId, String), String>,
    /// What the desktop declared in its `Attach`: an older one cannot decode the events, or send the commands, they name.
    capabilities: Vec<String>,
}

impl Peer {
    pub fn attach(
        engine: &HostEngine,
        id: ConnId,
        reply: Output,
        input: Input,
        socket: UnixStream,
        epoch: String,
    ) -> Self {
        Self {
            client: engine.attach(id),
            id,
            reply,
            input,
            socket,
            epoch,
            stopping: None,
            requests: BTreeMap::new(),
            home: BTreeSet::new(),
            capabilities: Vec::new(),
        }
    }

    pub fn restore(&mut self, engine: &HostEngine, attach: Attach) {
        self.capabilities = attach.capabilities;
        if attach.local_preferences {
            self.client.use_local_preferences();
        }
        if !self.decodes(READ_AT_BOTTOM) {
            self.client.read_on_focus();
        }
        if self.decodes(AUTOMATIONS) {
            self.client.use_automations();
        }
        if self.decodes(OPENCODE) {
            self.client.use_opencode();
        }
        let projects = attach.local_preferences && self.decodes(PROJECTS);
        let automations = attach.local_preferences && self.decodes(AUTOMATIONS);
        self.send(ServerFrame::Viewed(engine.viewed()));
        self.event(Event::Activity(engine.hosts().activity()), None);
        for command in [
            Command::Meta(MetaCommand::Load),
            Command::Composer(ComposerCommand::Load),
            Command::LoadSettings,
            Command::LoadSessions,
        ] {
            self.client.send(command);
        }
        if attach.local_preferences && self.decodes(TODOS) {
            self.client.send(Command::LoadTodos);
        }
        if projects {
            self.client.send(Command::Projects(ProjectsCommand::Load));
        }
        if automations {
            self.client
                .send(Command::Automations(AutomationsCommand::Load));
        }
        for (view, id, branch) in attach.views {
            self.client.restore(view, id, branch);
        }
    }

    fn decodes(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|c| c == capability)
    }

    pub fn disconnect(&self) {
        self.socket.shutdown(Shutdown::Both).ok();
    }
    pub fn send(&self, frame: ServerFrame) {
        if self.reply.try_send(frame).is_err() {
            self.disconnect();
        }
    }

    pub fn fail(&self, op_id: u64, message: String) {
        self.send(ServerFrame::Error {
            op_id: Some(op_id),
            message,
        });
    }

    /// A failed spawn can leave the machine before its driver releases the lock. Wait on actual generations.
    pub fn begin_stop(
        &mut self,
        engine: &HostEngine,
        op_id: u64,
        sessions: Vec<SessionId>,
    ) -> Vec<SessionId> {
        if self.stopping.is_some() {
            self.fail(op_id, "another stop is pending".into());
            return vec![];
        }
        let mut waiting = BTreeSet::new();
        let mut close = vec![];
        for id in sessions {
            if let Some((host, phase)) = engine.hosts().generation(&id)
                && waiting.insert(host)
                && phase != ccm_domain::backend::chat::HostPhase::Closing
            {
                close.push(id);
            }
        }
        self.stopping = Some((op_id, waiting));
        close
    }

    pub fn complete_stop(&mut self) {
        if let Some((op_id, _)) = self.stopping.take_if(|(_, waiting)| waiting.is_empty()) {
            self.send(ServerFrame::Ack { op_id });
        }
    }

    pub fn accepts_todos(&self) -> bool {
        self.decodes(TODOS)
    }

    pub fn accepts_projects(&self) -> bool {
        self.decodes(PROJECTS)
    }

    pub fn resolve(&self, command: &mut Command) -> bool {
        if let Command::Chat {
            session,
            command: ChatCommand::Answer { request, .. },
            ..
        } = command
        {
            let Some(raw) = self.requests.get(&(session.clone(), request.clone())) else {
                return false;
            };
            request.clone_from(raw);
        }
        true
    }

    pub fn event(&mut self, mut event: Event, operation: Option<Operation>) {
        let needs = match event {
            Event::Usage { .. } => Some(USAGE),
            Event::TurnImageRead { .. } => Some(MEDIA_SNAPSHOTS),
            Event::Todos(_) | Event::TodoResult { .. } => Some(TODOS),
            Event::Projects(_) | Event::ProjectAction { .. } => Some(PROJECTS),
            _ => None,
        };
        if needs.is_some_and(|capability| !self.decodes(capability)) {
            return;
        }
        if !self.client.localize(&mut event) {
            return;
        }
        if let Event::Activity(list) = &event {
            self.home = list
                .iter()
                .filter(|a| a.window.is_some())
                .map(|a| a.session.clone())
                .collect();
        }
        if let Event::Chat(env) = &mut event {
            let key = |request: &str| format!("{}:{}:{request}", self.id, env.host);
            let mut register = |raw: &mut String| {
                let local = key(raw);
                self.requests.insert(
                    (env.session.clone(), local.clone()),
                    std::mem::replace(raw, local),
                );
            };
            let settled = !matches!(env.event, ChatEvent::RequestSettled { ok: false, .. });
            match &mut env.event {
                ChatEvent::Request { card } => register(&mut card.id),
                ChatEvent::Snapshot { snapshot } => {
                    for card in &mut snapshot.requests {
                        register(&mut card.id);
                    }
                }
                ChatEvent::RequestCancelled { request }
                | ChatEvent::RequestSettled { request, .. } => {
                    *request = key(request);
                    if settled {
                        self.requests
                            .remove(&(env.session.clone(), request.clone()));
                    }
                }
                ChatEvent::Exit { .. } => {
                    self.requests.retain(|(id, _), _| id != &env.session);
                    if let Some((_, waiting)) = &mut self.stopping {
                        waiting.remove(&env.host);
                    }
                }
                _ => {}
            }
        }
        self.send(ServerFrame::Event {
            operation,
            event: Box::new(WireEvent(event)),
        });
    }
}
