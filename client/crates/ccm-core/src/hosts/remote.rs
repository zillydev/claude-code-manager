//! The daemon assigns windows and sequence numbers. Only the shim advances the queue and answers cards.

use super::{Hosts, Minted, Session, Step, launch::Wants};
use crate::driver::DriverSpec;
use crate::session_lock::LockDir;
use crate::shim::{Client, Connection, ShimConfig, ShimLaunch};
use crate::transport::local;
use ccm_domain::Event;
use ccm_domain::backend::chat::{Applied, ChatCommand, ChatEvent, PromptStage};
use ccm_domain::backend::shim::{ShimHello, ShimResponse};
use ccm_domain::machines::focus::RouterInput;
use ccm_domain::machines::host::{Claim, LiveTurn};
use ccm_domain::session::{PARENT_ENV, Provider, SessionId, SessionState};
use ccm_domain::window::WindowKey;
use std::io;
use std::os::unix::fs::{DirEntryExt, FileTypeExt, MetadataExt};
use std::sync::Arc;

/// Why a prompt comes back that was on its way to a host as that ended.
const CROSSED: &str = "the session's last host had just ended; send it again";

pub(super) struct Remote {
    pub client: Arc<Client>,
    pub pid: u32,
    pub started_ms: i64,
    pub state: SessionState,
}

impl From<Applied> for Wants {
    fn from(value: Applied) -> Self {
        Self { model: value.model, effort: value.effort, mode: value.mode, ultracode: value.ultracode, fast: value.fast }
    }
}

impl Hosts {
    pub fn shim_identity(&self, id: &SessionId) -> Option<(u32, i64)> {
        let state = self.inner.lock();
        let remote = state.sessions.get(state.forwards.get(id).unwrap_or(id))?.remote.as_ref()?;
        Some((remote.pid, remote.started_ms))
    }

    /// Returns the recovery records for the orchestrator. Buffered events precede the snapshot in the event sink.
    pub fn attach_shims(&self) -> io::Result<Vec<ShimHello>> {
        let Some(config) = self.inner.lock().launch.shims.clone() else { return Ok(vec![]) };
        local::prepare_runtime(&config.dir)?;
        let mut attached = vec![];
        for entry in std::fs::read_dir(&config.dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "sock") || !entry.file_type()?.is_socket() {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()).and_then(|s| SessionId::new(s).ok()) else { continue };
            if self.generation(&id).is_some() {
                continue;
            }
            match Connection::connect(&path) {
                Ok(connection) => {
                    let result = self.step(|step| step.restore(connection));
                    match result {
                        Ok(hello) => attached.push(*hello),
                        Err(err) => eprintln!("ccm-core: attaching {id}: {err}"),
                    }
                }
                Err(err) if Connection::stale(&path, &err) => {
                    // A replacement may have bound the same name between readdir and connect.
                    if path.symlink_metadata().is_ok_and(|meta| meta.ino() == entry.ino() && meta.file_type().is_socket()) {
                        std::fs::remove_file(&path).ok();
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => eprintln!("ccm-core: connecting to {id}: {err}"),
            }
        }
        Ok(attached)
    }

    /// Wait for the last live event before each Detach acknowledgement without holding the event sink's lock.
    pub fn detach_for_reload(&self) {
        let clients = {
            let mut st = self.inner.lock();
            if st.launch.shims.is_none() {
                return;
            }
            st.quitting = true;
            let clients: Vec<_> = st.sessions.values().filter_map(Session::client).collect();
            for client in &clients {
                client.detach();
            }
            clients
        };
        for client in clients {
            client.wait_end();
        }
        let mut st = self.inner.lock();
        let slots: Vec<_> = st.registry.slots().map(|(id, slot)| (id.clone(), slot.host)).collect();
        for (id, host) in slots {
            if st.sessions.get(&id).is_some_and(|s| s.remote.is_some()) {
                st.registry.spawn_failed(&id, host);
                st.generations.remove(&host);
                st.sessions.remove(&id);
                st.forwards.retain(|_, to| to != &id);
            }
        }
        let st = &mut *st;
        st.activity.retain(|row| st.sessions.contains_key(&row.session));
        st.owners.retain(|id, _| st.sessions.contains_key(id));
        self.inner.released.notify_all();
    }
}

impl Session {
    pub(super) fn client(&self) -> Option<Arc<Client>> {
        self.remote.as_ref().map(|r| r.client.clone())
    }
}

impl Step<'_> {
    pub(super) fn start_remote(
        &mut self,
        host: u64,
        config: ShimConfig,
        provider: Provider,
        spec: DriverSpec,
        minted: bool,
    ) -> Result<(), String> {
        let locks = self.st.launch.locks.clone().unwrap_or_else(|| LockDir { dir: config.dir.join("locks"), owner: "ccm shim".into() });
        let returned = self.inner.stores.returned.path().map(ToOwned::to_owned).unwrap_or_else(|| config.dir.join("returned.json"));
        let pending = self.inner.stores.pending.path().map(ToOwned::to_owned);
        let launch = ShimLaunch {
            automation: ccm_domain::backend::run::Attempt::from_vars(|key| {
                spec.env.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.clone())
            })?,
            provider,
            spec,
            locks,
            dir: config.dir,
            idle_ttl_ms: config.idle_ttl.as_millis().try_into().unwrap_or(u64::MAX),
            minted,
            returned,
            pending,
        };
        let connection = Connection::spawn(&config.exe, launch).map_err(|e| e.to_string())?;
        self.install(host, connection, false).map(drop).map_err(|e| e.to_string())
    }

    fn restore(&mut self, connection: Connection) -> io::Result<Box<ShimHello>> {
        let id = connection.hello.launch_id.clone();
        let canonical = &connection.hello.canonical_id;
        if self.st.registry.slot(canonical).is_some() {
            return Err(io::Error::other("canonical session already hosted"));
        }
        let Claim::Spawn { host, starting } = self.st.registry.claim(&id) else { return Err(io::Error::other("duplicate shim")) };
        self.st.generations.insert(host, id.clone());
        self.emit(Event::Chat(*starting));
        let result = self.install(host, connection, true);
        if result.is_err() {
            self.st.registry.spawn_failed(&id, host);
            self.st.generations.remove(&host);
        }
        result
    }

    fn install(&mut self, host: u64, connection: Connection, restoring: bool) -> io::Result<Box<ShimHello>> {
        let weak = Arc::downgrade(self.inner);
        let (hello, client) = connection.listen(move |response| {
            if let Some(inner) = weak.upgrade() {
                Hosts { inner }.step(|step| step.response(host, response));
            }
        })?;
        let id = &hello.launch_id;
        let mut s = if restoring {
            self.st.sessions.remove(&hello.canonical_id);
            Session::new(hello.provider, hello.cwd.clone().into())
        } else {
            self.st.sessions.remove(id).ok_or_else(|| io::Error::other("missing launch session"))?
        };
        s.remote = Some(Remote { client, pid: hello.pid, started_ms: hello.started_ms, state: hello.state });
        if restoring && let Some(ctx) = &hello.automation {
            s.env.extend(ctx.env());
        }
        if restoring && let Some(parent) = &hello.parent {
            s.env.push((PARENT_ENV.to_owned(), parent.clone()));
        }
        self.st.catalog.insert(id.clone(), (hello.provider, Some(hello.cwd.clone())));
        self.st.sessions.insert(id.clone(), s);
        if hello.minted {
            self.st.minted.insert(id.clone(), Minted { cwd: hello.cwd.clone(), hosted: true });
        }
        self.apply_hello(host, &hello, restoring);
        Ok(hello)
    }

    fn apply_hello(&mut self, host: u64, hello: &ShimHello, restoring: bool) {
        let Some(current) = self.st.generations.get(&host).cloned() else { return };
        let id = &current;
        let canonical = &hello.canonical_id;
        let named = hello.buffered.iter().any(|e| matches!(e, ChatEvent::Info { info } if info.session.as_ref() == Some(canonical)));
        if id != canonical && !named {
            self.rekey(id, canonical, host);
        }
        for event in &hello.buffered {
            self.relay(&self.current(id), host, event.clone());
        }
        if self.st.registry.phase(canonical) != hello.phase {
            self.relay(canonical, host, ChatEvent::Phase { phase: hello.phase });
        }
        if let Some(s) = self.st.sessions.get_mut(canonical) {
            if let Some(remote) = &mut s.remote {
                remote.state = hello.state;
                s.waiting_since_ms = hello.waiting_since_ms.or(s.waiting_since_ms);
            }
            s.wants = hello.wants.clone().into();
            s.settings = hello.snapshot.settings.clone();
            s.info = hello.snapshot.info.clone();
            s.run = hello.snapshot.run;
            s.live = LiveTurn::from_snapshot(&hello.snapshot);
            s.failure = hello.snapshot.failure.clone();
            s.activity = hello.snapshot.activity.clone();
        }
        if restoring || hello.overflowed {
            if let Some(info) = &hello.snapshot.info {
                self.cache_info(info, !info.models.is_empty());
            }
            self.note(canonical, ChatEvent::Snapshot { snapshot: Box::new(hello.snapshot.clone()) });
        }
    }

    fn response(&mut self, host: u64, response: ShimResponse) {
        let Some(id) = self.st.generations.get(&host).cloned() else { return };
        match response {
            ShimResponse::Hello(hello) => self.apply_hello(host, &hello, true),
            ShimResponse::Event { event } => self.relay(&id, host, event),
            ShimResponse::State { state } => {
                if let Some(remote) = self.st.sessions.get_mut(&id).and_then(|s| s.remote.as_mut()) {
                    remote.state = state;
                }
            }
            ShimResponse::CommandDone { wants } => {
                if let Some(s) = self.st.sessions.get_mut(&id) {
                    s.wants = wants.into();
                }
            }
            ShimResponse::Exited { exit } => self.relay(&id, host, ChatEvent::Exit { exit }),
            ShimResponse::Error { message } => self.emit(Event::Failed { what: format!("session {id}"), error: message }),
            _ => {}
        }
    }

    fn relay(&mut self, id: &SessionId, host: u64, event: ChatEvent) {
        if matches!(event, ChatEvent::Exit { .. }) {
            let crossed = self.st.sessions.get(id).and_then(Session::client).map(|client| client.untaken());
            for (prompt, back) in crossed.unwrap_or_default() {
                self.refuse_send(id, prompt, back, CROSSED, true);
            }
        }
        let Some(s) = self.st.sessions.get_mut(id) else { return };
        s.fold(&event);
        match &event {
            ChatEvent::Usage { .. } => return self.driver_event(host, event),
            ChatEvent::Info { info } => {
                self.cache_info(info, !info.models.is_empty());
            }
            ChatEvent::Prompt { prompt, stage: PromptStage::Started | PromptStage::Steered } => {
                self.st.minted.remove(id);
                if let Some(owners) = self.st.owners.get_mut(id) {
                    owners.remove(prompt);
                }
            }
            ChatEvent::Returned { prompts, returned, owner: None } => {
                self.deliver(id, prompts.clone(), returned.clone());
                if let Some(owners) = self.st.owners.get_mut(id) {
                    for p in prompts {
                        owners.remove(p);
                    }
                }
                return;
            }
            _ => {}
        }
        let to = match &event {
            ChatEvent::Info { info } => info.session.clone().filter(|to| to != id),
            _ => None,
        };
        let exit = matches!(event, ChatEvent::Exit { .. });
        let envelope = self.st.registry.relay(id, event);
        self.emit(Event::Chat(envelope));
        if let Some(to) = to {
            self.rekey(id, &to, host);
        }
        if exit {
            self.exited(id, host);
        }
    }

    pub(super) fn forward(&mut self, id: &SessionId, window: &str, command: ChatCommand, owner: Option<u64>) {
        if matches!(command, ChatCommand::Answer { .. })
            && let Some(window) = WindowKey::parse(window)
        {
            self.router(RouterInput::HostTouched { session: id.clone(), window });
        }
        let Some(remote) = self.st.sessions.get(id).and_then(|s| s.remote.as_ref()) else { return };
        if let Some(command) = spoken(command, remote.client.closes_idle, remote.state) {
            remote.client.command(command, owner);
        }
    }
}

/// `command` as the shim takes it. For one that knows no `CloseIdle` the last state it reported stands in for its own check.
fn spoken(command: ChatCommand, closes_idle: bool, state: SessionState) -> Option<ChatCommand> {
    match command {
        ChatCommand::CloseIdle if !closes_idle => (!state.is_busy()).then_some(ChatCommand::Close { force: false }),
        command => Some(command),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shim_that_predates_close_idle_is_asked_to_close_only_while_it_reports_idle() {
        use SessionState::{AwaitingInput, Background, Idle, Running};
        assert_eq!(spoken(ChatCommand::CloseIdle, false, Idle), Some(ChatCommand::Close { force: false }));
        for busy in [Running, Background, AwaitingInput] {
            assert_eq!(spoken(ChatCommand::CloseIdle, false, busy), None);
            assert_eq!(spoken(ChatCommand::CloseIdle, true, busy), Some(ChatCommand::CloseIdle), "it checks for itself");
            assert_eq!(spoken(ChatCommand::Stop, false, busy), Some(ChatCommand::Stop));
        }
    }
}
