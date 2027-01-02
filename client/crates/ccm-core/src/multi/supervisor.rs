mod documents;
mod link;
mod retry;
use super::{
    ConnectError, Timing, TransportConnector, clock,
    replay::{Ask, ImageKey, Pending, Replay},
};
use crate::transport::{Connection, Transport, framing};
use crate::{
    Backend, Command, DataPaths, Event, Waker, real, timing,
    util::{lock, thread, wait},
};
use ccm_domain::{
    CloseDecision, Provider, SessionId, archive,
    backend::{
        ComposerCommand, MetaCommand, ProjectsCommand, SessionActivity,
        chat::{ChatCommand, PromptId},
        wire::*,
    },
    close_decision,
};
use ccm_domain::{MachineConfig, MachineErrorKind, MachineId, MachineSnapshot, MachineStatus};
use link::Endpoint;
use std::collections::BTreeMap;
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicU64, Ordering},
    mpsc::{self, SyncSender},
};
use std::time::{Duration, Instant};

pub struct DaemonBackend {
    paths: DataPaths,
    shared: Arc<ConnectionSupervisor>,
}

pub struct ConnectionSupervisor {
    endpoint: Endpoint,
    timing: Timing,
    hello: Hello,
    local_preferences: bool,
    next: AtomicU64,
    state: Mutex<State>,
    changed: Condvar,
}

struct Link {
    tx: SyncSender<ClientFrame>,
    close: Waker,
}

#[derive(Default)]
struct State {
    welcome: Option<Welcome>,
    generation: u64,
    retries: u32,
    since: Option<i64>,
    /// The last connection's `server_now - local_now`, kept while offline.
    clock_offset_ms: i64,
    immediate: bool,
    probing: bool,
    snapshot: Option<MachineSnapshot>,
    link: Option<Link>,
    replay: Replay,
    events: Vec<(Option<Operation>, Event)>,
    wakers: Vec<Waker>,
    viewed: BTreeMap<SessionId, i64>,
    viewed_changed: bool,
    activity: Vec<SessionActivity>,
    documents: documents::Documents,
    sends: BTreeMap<u64, Pending>,
    replies: BTreeMap<u64, Option<Result<(), String>>>,
    /// The asks out by operation: one with no answer left to come is refused, never dropped.
    asks: BTreeMap<u64, Ask>,
    quitting: bool,
    ended: bool,
    /// The other end is no daemon this app can use, so nothing tries to reconnect.
    refused: bool,
}

impl State {
    fn dispatch_reads(&mut self) {
        if !self.quitting
            && let Some(link) = &self.link
        {
            self.replay.dispatch(&link.tx);
        }
    }

    fn failed(&mut self, what: &str, error: String) {
        self.events.push((None, Event::Failed { what: what.into(), error }));
    }
    fn refuse(&mut self, command: &ProjectsCommand, why: &str) {
        self.events.push((None, command.refusal(why)));
    }
    fn restore(&mut self, pending: Pending, reason: &str) {
        self.events.extend(pending.returned(reason).map(|e| (None, e)));
    }
}

/// Whether `command` says OpenCode's name, which ends the connection to a daemon that can't decode it.
fn names_opencode(command: &Command) -> bool {
    let named = match command {
        Command::Chat { command: ChatCommand::SetProvider { provider }, .. } => Some(*provider),
        Command::RefreshUsage { provider } => *provider,
        // The command itself came with OpenCode.
        Command::ChooseProvider { .. } => return true,
        _ => None,
    };
    named == Some(Provider::OpenCode)
}

fn notify(wakers: Vec<Waker>) {
    for wake in wakers {
        wake();
    }
}

impl ConnectionSupervisor {
    fn id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// The daemon holds these marks: a reconnect need not say them again.
    fn settle_marks(&self, s: &mut State) {
        let offset_ms = self.skew(s.clock_offset_ms);
        s.replay.settled(&s.viewed, offset_ms);
    }

    fn receive(&self, generation: u64, frame: ServerFrame) -> bool {
        let mut s = lock(&self.state);
        if s.generation != generation || s.link.is_none() {
            return false;
        }
        match frame {
            ServerFrame::Welcome(_) | ServerFrame::Detached => return false,
            // Only this process says how its connections stand.
            ServerFrame::Event { event, .. } if matches!(event.0, Event::Machine(_) | Event::MachineEvent { .. }) => {}
            ServerFrame::Event { event, .. }
                if !self.local_preferences && matches!(event.0, Event::Todos(_) | Event::TodoResult { .. }) => {}
            ServerFrame::Event { event, operation } => {
                if s.events.len() >= 8192 {
                    s.events.retain(|(_, e)| {
                        matches!(
                            e,
                            Event::TodoResult { .. }
                                | Event::SessionCreated { .. }
                                | Event::ImageRead { .. }
                                | Event::TurnImageRead { .. }
                                | Event::AttachmentRead { .. }
                                | Event::StashBlobRead { .. }
                        ) || matches!(e,Event::Chat(c) if matches!(c.event,ccm_domain::backend::ChatEvent::Returned{..}))
                    });
                    return false;
                }
                if let Some(snapshot) = &mut s.snapshot {
                    snapshot.last_seen_ms = Some((self.timing.now)());
                }
                match &event.0 {
                    Event::ImageRead { .. } | Event::TurnImageRead { .. } | Event::AttachmentRead { .. } | Event::StashBlobRead { .. } => {
                        s.replay.answered(&event.0);
                        s.dispatch_reads();
                    }
                    Event::Activity(list) => {
                        s.replay.activity(list);
                        s.activity.clone_from(list);
                    }
                    Event::SessionRekeyed { from, to } => {
                        s.replay.rekey(from, to);
                        for pending in s.sends.values_mut().filter(|p| p.session == *from) {
                            pending.session.clone_from(to);
                        }
                        s.asks.values_mut().for_each(|ask| ask.rekey(from, to));
                    }
                    Event::Deleted { sessions, .. } => {
                        s.replay.deleted(sessions);
                    }
                    Event::SessionCreated { ask, .. } => s.replay.created(*ask),
                    Event::AutomationRuns(_) | Event::AutomationLog(_) => s.replay.automation_read(&event.0),
                    _ => {}
                }
                s.asks.retain(|_, ask| !ask.answered_by(&event.0));
                s.events.push((operation, event.0));
            }
            ServerFrame::Viewed(viewed) => {
                s.viewed = viewed;
                s.viewed_changed = true;
                self.settle_marks(&mut s);
            }
            ServerFrame::Pong(0) => s.retries = 0,
            ServerFrame::Pong(nonce) | ServerFrame::Ack { op_id: nonce } => {
                s.sends.remove(&nonce);
                if let Some(slot) = s.replies.get_mut(&nonce).filter(|slot| slot.is_none()) {
                    *slot = Some(Ok(()));
                }
            }
            ServerFrame::Error { op_id, message } => {
                if let Some(id) = op_id {
                    if let Some(answer) = s.replay.refused(id, &message) {
                        s.events.push((None, answer));
                        s.dispatch_reads();
                    }
                    if let Some(pending) = s.sends.remove(&id) {
                        s.restore(pending, &message);
                    }
                    if let Some(slot) = s.replies.get_mut(&id).filter(|slot| slot.is_none()) {
                        *slot = Some(Err(message.clone()));
                    }
                }
                if let Some(ask) = op_id.and_then(|id| s.asks.remove(&id)) {
                    s.events.push((None, ask.refusal(&message)));
                } else {
                    let what = op_id.map_or("daemon", |id| s.documents.failed(id));
                    s.failed(what, message);
                }
            }
        }
        self.changed.notify_all();
        let wakers = s.wakers.clone();
        drop(s);
        notify(wakers);
        true
    }

    fn lost(self: &Arc<Self>, generation: u64, why: String) {
        let mut s = lock(&self.state);
        if generation != s.generation {
            return;
        }
        let Some(link) = s.link.take() else { return };
        s.replay.interrupted();
        for slot in s.replies.values_mut().filter(|v| v.is_none()) {
            *slot = Some(Err(why.clone()));
        }
        for (_, ask) in std::mem::take(&mut s.asks) {
            s.events.push((None, ask.refusal("The connection was lost before an answer. The change may have been made.")));
        }
        for (_, pending) in std::mem::take(&mut s.sends) {
            s.restore(pending, "Delivery is uncertain. Check the transcript before sending again.");
        }
        let retry = !s.quitting;
        s.ended = !retry;
        if retry {
            s.since = Some((self.timing.now)());
            s.offline(why);
        }
        let wakers = s.wakers.clone();
        self.changed.notify_all();
        drop(s);
        (link.close)();
        drop(link);
        notify(wakers);
        if retry {
            let shared = self.clone();
            if let Err(e) = thread("ccm-reattach", move || shared.retry(false)) {
                self.give_up(e.to_string());
            }
        }
    }

    fn give_up(&self, reason: String) {
        let mut s = lock(&self.state);
        if s.quitting || s.link.is_some() {
            return;
        }
        s.ended = true;
        s.failed("reattach", reason);
        self.changed.notify_all();
        let wakers = s.wakers.clone();
        drop(s);
        notify(wakers);
    }

    fn queue(self: &Arc<Self>, mut frame: ClientFrame) -> u64 {
        let mut s = lock(&self.state);
        let generation = s.generation;
        if let ClientFrame::Command { op_id, command } = &mut frame {
            s.replay.observe(&command.0);
            if let Command::WindowReading { seen_ms, .. } = &mut command.0 {
                *seen_ms = clock::remote_ms(self.skew(s.clock_offset_ms), *seen_ms);
                self.settle_marks(&mut s);
            }
            if let Command::Meta(meta) = &mut command.0 {
                clock::remote_meta(self.skew(s.clock_offset_ms), meta);
            }
            if s.link.is_some() {
                s.documents.sent(*op_id, &command.0);
            }
            if let Some(pending) = Pending::from(&command.0) {
                s.sends.insert(*op_id, pending);
            }
            if s.link.is_some()
                && !s.quitting
                && let Some(ask) = Ask::from(&command.0)
            {
                s.asks.insert(*op_id, ask);
            }
        }
        if s.quitting && !matches!(frame, ClientFrame::Detach) || s.link.is_none() {
            if let ClientFrame::Command { op_id, command } = frame {
                if let Some(pending) = s.sends.remove(&op_id) {
                    s.restore(pending, "Disconnected. Send again after reconnecting.");
                } else if let Some(ask) = Ask::from(&command.0).filter(|_| !s.quitting) {
                    s.events.push((None, ask.refusal("disconnected")));
                } else if !s.quitting {
                    match command.0 {
                        Command::WindowOpened { .. }
                        | Command::WindowClosed { .. }
                        | Command::WindowListening { .. }
                        | Command::WindowFocused { .. }
                        | Command::WindowBlurred { .. }
                        | Command::WindowShows { .. }
                        | Command::WindowReading { .. }
                        | Command::ClaimHosts { .. }
                        | Command::OpenTranscript { .. }
                        | Command::CloseTranscript { .. }
                        | Command::Automations(_)
                        | Command::LoadTodos
                        | Command::LoadSessions => {}
                        // It is asked again on reconnect, if one is still to come.
                        Command::NewSession { .. } if !s.ended && !s.refused => {}
                        Command::ListDirs { path } => {
                            s.events.push((None, Event::DirListing { path, listing: Err("disconnected".into()) }))
                        }
                        Command::Projects(command) => s.refuse(&command, "disconnected"),
                        _ => s.failed("daemon", "disconnected".into()),
                    }
                }
            }
            let wakers = s.wakers.clone();
            drop(s);
            notify(wakers);
        } else if let Some(link) = &s.link
            && link.tx.try_send(frame).is_err()
        {
            drop(s);
            self.lost(generation, "daemon write queue unavailable".into());
        }
        generation
    }
}

impl DaemonBackend {
    pub fn connect<T: Transport + Clone + 'static>(transport: &T, build_id: String, attach: Attach) -> Result<Self, String> {
        let state = State { replay: Replay::new(&attach), ..State::default() };
        let shared = Arc::new(ConnectionSupervisor {
            endpoint: Endpoint::Local(Arc::new(transport.clone())),
            timing: Timing::default(),
            hello: Hello { protocol_min: PROTOCOL, protocol_max: PROTOCOL, build_id },
            local_preferences: attach.local_preferences,
            next: AtomicU64::new(1),
            state: Mutex::new(state),
            changed: Condvar::new(),
        });
        let welcome = shared.start(Some(attach)).map_err(|e| e.message)?;
        let paths = DataPaths { config_dir: welcome.config_dir.into(), status_file: welcome.status_file.into() };
        Ok(Self { paths, shared })
    }

    pub fn welcome(&self) -> Welcome {
        lock(&self.shared.state).welcome.clone().unwrap_or_else(|| unreachable!("a connected backend has completed Hello"))
    }

    fn request(&self, frame: impl FnOnce(u64) -> ClientFrame, timeout: Duration) -> Result<(), String> {
        let id = self.shared.id();
        let frame = frame(id);
        let ping = matches!(frame, ClientFrame::Ping(_));
        lock(&self.shared.state).replies.insert(id, None);
        let generation = self.shared.queue(frame);
        let deadline = Instant::now() + timeout;
        let mut s = lock(&self.shared.state);
        while s.link.is_some() && s.generation == generation && s.replies.get(&id) == Some(&None) && Instant::now() < deadline {
            s = wait(&self.shared.changed, s, deadline.saturating_duration_since(Instant::now()));
        }
        let result = s.replies.remove(&id).flatten().unwrap_or_else(|| Err("no acknowledgement from daemon".into()));
        drop(s);
        if ping && let Err(why) = &result {
            self.shared.lost(generation, why.clone());
        }
        result
    }

    /// Whether the daemon's last `Welcome` offered `capability`; never before one.
    pub fn offers(&self, capability: &str) -> bool {
        lock(&self.shared.state).welcome.as_ref().is_some_and(|w| w.capabilities.iter().any(|c| c == capability))
    }

    pub fn ping(&self) -> Result<(), String> {
        if self.welcome().capabilities.iter().any(|c| c == "barrier") {
            self.request(|op_id| ClientFrame::Barrier { op_id }, Duration::from_secs(3))
        } else {
            self.request(ClientFrame::Ping, Duration::from_secs(3))
        }
    }
    pub fn send_with_id(&self, command: Command) -> u64 {
        let op_id = self.shared.id();
        // An older daemon cannot decode it and would drop the connection.
        if matches!(command, Command::RefreshUsage { .. }) && !self.offers(USAGE) {
            return op_id;
        }
        if names_opencode(&command) && !self.offers(OPENCODE) {
            return op_id;
        }
        if matches!(command, Command::WriteStashBlob { .. }) && !self.offers(PROMPT_STASH) {
            return op_id;
        }
        // Kept for the replay: the daemon may be a newer one after a reconnect.
        if matches!(command, Command::WindowReading { .. }) && !self.offers(READ_AT_BOTTOM) {
            lock(&self.shared.state).replay.observe(&command);
            return op_id;
        }
        if matches!(command, Command::Todo { .. } | Command::LoadTodos) && (!self.shared.local_preferences || !self.offers(TODOS)) {
            if let Some(ask) = Ask::from(&command) {
                self.answer(ask.refusal("Local todos unavailable"));
            }
            return op_id;
        }
        if let Command::Projects(projects) = &command {
            let asks = matches!(projects, ProjectsCommand::Act { .. });
            let automates = matches!(projects, ProjectsCommand::Act { action, .. } if action.needs_automations());
            if !self.offers(PROJECTS) || automates && !self.works_automations() {
                if asks {
                    self.answer(projects.refusal("The ccm daemon is older than this app. Restart it to change projects."));
                }
                return op_id;
            }
        }
        if let Command::Automations(automations) = &command
            && !self.works_automations()
        {
            match automations.refusal("The ccm daemon is older than this app. Restart it to work automations.") {
                Some(refused) => self.answer(refused),
                None => lock(&self.shared.state).replay.observe(&command),
            }
            return op_id;
        }
        let command = match command {
            // It would drop the connection over a name it cannot decode; its own Close still spares a pending question.
            Command::Chat { session, window, command: ChatCommand::CloseIdle } if !self.offers(CLOSE_IDLE) => {
                Command::Chat { session, window, command: ChatCommand::Close { force: false } }
            }
            // It would drop the mark on its next write too; the stored document takes back what the window showed.
            Command::Meta(MetaCommand::SetArchived { at_ms, .. }) if !self.offers(ARCHIVE) => {
                // Held while it was away, this can be the first the app hears of what its daemon lacks.
                if at_ms.is_some() {
                    let error = archive::older(self.shared.endpoint.label());
                    self.answer(Event::Failed { what: archive::FAILURE.into(), error });
                }
                Command::Meta(MetaCommand::Load)
            }
            // Answered with the stored document, as the write would be; the app keeps the creation while it runs.
            Command::Composer(ComposerCommand::SetCreation { .. }) if !self.offers(CREATIONS) => Command::Composer(ComposerCommand::Load),
            command => command,
        };
        let key = match command {
            Command::ReadImage { path } => ImageKey::Transcript(path),
            Command::ReadTurnImage { key } => {
                if self.offers(MEDIA_SNAPSHOTS) {
                    ImageKey::TurnImage(key)
                } else {
                    ImageKey::Transcript(key.path)
                }
            }
            Command::ReadAttachment { path } => ImageKey::Attachment(path),
            Command::ReadStashBlob { blob } => ImageKey::StashBlob(blob),
            other => {
                self.shared.queue(ClientFrame::Command { op_id, command: Box::new(WireCommand(other)) });
                return op_id;
            }
        };
        let mut state = lock(&self.shared.state);
        state.replay.read(op_id, key);
        state.dispatch_reads();
        op_id
    }
    /// Automations need a daemon that offers them, on this machine.
    fn works_automations(&self) -> bool {
        self.shared.local_preferences && self.offers(AUTOMATIONS)
    }

    /// Queues `event` as the answer to a command the daemon was not sent.
    fn answer(&self, event: Event) {
        let mut s = lock(&self.shared.state);
        s.events.push((None, event));
        let wakers = s.wakers.clone();
        drop(s);
        notify(wakers);
    }

    pub fn drain_with_operations(&self) -> Vec<(Option<Operation>, Event)> {
        let mut s = lock(&self.shared.state);
        let mut events = std::mem::take(&mut s.events);
        if let Some(w) = s.welcome.clone() {
            events.retain(|(op, event)| s.documents.accept(&w, op.as_ref(), event));
        }
        events
    }
}

impl Backend for DaemonBackend {
    fn send(&self, command: Command) {
        self.send_with_id(command);
    }
    fn drain(&self) -> Vec<Event> {
        self.drain_with_operations().into_iter().map(|(_, event)| event).collect()
    }
    fn add_waker(&self, waker: Waker) {
        lock(&self.shared.state).wakers.push(waker)
    }
    fn guard(&self, window: Option<&str>) -> CloseDecision {
        if window.is_some() {
            return CloseDecision::Allow;
        }
        close_decision(lock(&self.shared.state).activity.iter().map(|a| (&a.session, a.state)))
    }
    fn now_ms(&self) -> i64 {
        crate::util::now_ms()
    }
    fn utc_offset_min(&self, at_ms: i64) -> i32 {
        real::offset_at_instant(at_ms.div_euclid(1000), &*real::os_offset_at())
    }
    fn paths(&self) -> &DataPaths {
        &self.paths
    }
    fn viewed(&self) -> BTreeMap<SessionId, i64> {
        lock(&self.shared.state).viewed.clone()
    }
    fn initial_documents_queued(&self) -> bool {
        true
    }
    fn take_viewed_update(&self) -> Option<BTreeMap<SessionId, i64>> {
        let mut s = lock(&self.shared.state);
        std::mem::take(&mut s.viewed_changed).then(|| s.viewed.clone())
    }
    fn shutdown(&self) {
        self.detach()
    }
    fn detach(&self) {
        let mut state = lock(&self.shared.state);
        if state.quitting {
            return;
        }
        state.quitting = true;
        self.shared.changed.notify_all();
        if state.link.is_none() {
            return;
        }
        let generation = state.generation;
        drop(state);
        self.shared.queue(ClientFrame::Detach);
        let deadline = Instant::now() + timing::EXIT_AFTER_FLUSH;
        let mut s = lock(&self.shared.state);
        while !s.ended && Instant::now() < deadline {
            s = wait(&self.shared.changed, s, deadline.saturating_duration_since(Instant::now()));
        }
        drop(s);
        self.shared.lost(generation, "detach timed out".into());
    }
    fn ack_returned(&self, session: &SessionId, prompts: &[PromptId]) {
        self.shared.queue(ClientFrame::AckReturned { session: session.clone(), prompts: prompts.to_vec() });
    }
    fn stop_sessions(&self, sessions: &[SessionId]) -> Result<(), String> {
        self.request(|op_id| ClientFrame::StopSessions { op_id, sessions: sessions.to_vec() }, timing::HOST_END)
    }
}

impl Drop for DaemonBackend {
    fn drop(&mut self) {
        self.detach();
    }
}

#[cfg(test)]
mod tests;
