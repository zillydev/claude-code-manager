//! One thread owns the machine and handles I/O for its effects. The wall time shared by a journal entry and its
//! watch lines is independent of the monotonic deadline that woke the loop.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;

use claude_code_manager_core::store::paths::Roots;

use super::conn::{Msg, Reply};
use super::disk;
use super::host::{Host, Reduce};
use super::ui::Peer;
use crate::clock::Clock;
use crate::config::OrchConfig;
use crate::journal::{Index, Journal, Live};
use crate::lock::DaemonLocks;
use crate::machine::{ConnId, Effect, Input, Machine, UiChat, rows};
use crate::protocol::{Envelope, Listing, Request, Response, WatchLine, line};
use ccm_domain::{
    Command, Event,
    backend::{ChatCommand, ChatEvent, wire::*},
};

pub struct Daemon {
    cfg: OrchConfig,
    clock: Arc<dyn Clock>,
    machine: Machine,
    host: Host,
    journal: Journal,
    roots: Roots,
    replies: BTreeMap<ConnId, Sender<Reply>>,
    peers: BTreeMap<ConnId, Peer>,
    rev: u64,
    index: Option<Index>,
    reduce: Reduce,
    _held: DaemonLocks,
    stop: Arc<AtomicBool>,
    accepting: Option<JoinHandle<()>>,
}

impl Daemon {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cfg: OrchConfig,
        clock: Arc<dyn Clock>,
        machine: Machine,
        host: Host,
        journal: Journal,
        held: DaemonLocks,
        stop: Arc<AtomicBool>,
        accepting: JoinHandle<()>,
    ) -> Daemon {
        let roots = disk::roots(&cfg);
        Daemon {
            cfg,
            clock,
            machine,
            host,
            journal,
            roots,
            replies: BTreeMap::new(),
            peers: BTreeMap::new(),
            rev: 0,
            index: None,
            reduce: Reduce::default(),
            _held: held,
            stop,
            accepting: Some(accepting),
        }
    }

    pub fn run(mut self, rx: &Receiver<Msg>) {
        loop {
            self.pump(None);
            if self.machine.exited() {
                break;
            }
            let msg = match self.clock.wait_budget(self.machine.next_deadline()) {
                None => rx.recv().ok(),
                Some(budget) => match rx.recv_timeout(budget) {
                    Ok(msg) => Some(msg),
                    Err(RecvTimeoutError::Timeout) => Some(Msg::Wake),
                    Err(RecvTimeoutError::Disconnected) => None,
                },
            };
            match msg {
                None => break,
                Some(Msg::Wake) => {}
                Some(Msg::Attach {
                    conn,
                    attach,
                    input,
                    reply,
                    socket,
                    epoch,
                }) => {
                    let peer = Peer::attach(&self.host.engine, conn, reply, input, socket, epoch);
                    let peer = self.peers.entry(conn).or_insert(peer);
                    peer.restore(&self.host.engine, attach);
                    self.pump(Some(conn));
                }
                Some(Msg::Ui { conn }) => {
                    if let Some((frame, size)) =
                        self.peers.get(&conn).and_then(|peer| peer.input.pop())
                    {
                        self.ui(conn, frame, size)
                    }
                }
                Some(Msg::Gone { conn }) => {
                    self.peers.remove(&conn);
                    self.replies.remove(&conn);
                    self.step(Input::Gone { conn });
                }
                Some(Msg::Request {
                    conn,
                    envelope,
                    reply,
                }) => {
                    self.replies.insert(conn, reply);
                    self.request(conn, envelope);
                }
            }
            self.step(Input::Presence {
                attached: !self.peers.is_empty(),
                pending: self.host.engine.pending(),
            });
            if self
                .machine
                .next_deadline()
                .is_some_and(|at| at <= self.clock.now())
            {
                self.step(Input::Tick);
            }
        }
        self.finish();
    }

    /// Feeds the machine every queued hosts event, and what those effects make the hosts say in turn.
    fn pump(&mut self, origin: Option<ConnId>) {
        loop {
            let events = self.host.engine.drain();
            if events.is_empty() {
                break;
            }
            for mut event in events {
                // The CLI routing key never owns a desktop link.
                if let Event::OpenSession { window, .. } = &mut event
                    && window.as_deref() == Some(super::host::WINDOW)
                {
                    *window = origin
                        .and_then(|id| self.peers.get(&id))
                        .and_then(|peer| peer.client.primary_window());
                }
                let commit = matches!(
                    event,
                    Event::Meta { .. } | Event::Composer { .. } | Event::Settings(_)
                );
                if commit {
                    self.rev += 1;
                }
                for (id, peer) in &mut self.peers {
                    let recipient = match &event {
                        Event::SessionCreated { .. }
                        | Event::LinkRefused { .. }
                        | Event::OpenSession { window: None, .. } => Some(*id) == origin,
                        Event::Chat(e) if matches!(e.event, ChatEvent::Snapshot { .. }) => {
                            Some(*id) == origin
                        }
                        Event::Chat(e) if let ChatEvent::Returned { owner, .. } = &e.event => owner
                            .map_or_else(|| peer.home.contains(&e.session), |client| client == *id),
                        _ => true,
                    };
                    if recipient {
                        // Client zero owns daemon-authored edits such as rekeys and automatic titles.
                        let operation = commit.then(|| Operation {
                            daemon_epoch: peer.epoch.clone(),
                            origin_client: 0,
                            op_id: 0,
                            rev: self.rev,
                        });
                        peer.event(event.clone(), operation);
                    }
                }
                for input in self.reduce.inputs(event) {
                    self.step(input);
                }
            }
        }
        if let Some(viewed) = self.host.engine.viewed_update() {
            for peer in self.peers.values() {
                peer.send(ServerFrame::Viewed(viewed.clone()));
            }
        }
        self.answers(None);
        for peer in self.peers.values_mut() {
            peer.complete_stop();
        }
    }

    fn answers(&mut self, origin: Option<(ConnId, u64)>) {
        let mut broadcast = Vec::new();
        for (id, peer) in &mut self.peers {
            for event in peer.client.drain() {
                if let Event::Failed { what, error } = &event
                    && matches!(
                        what.as_str(),
                        "save settings" | "meta" | "composer" | "device preferences"
                    )
                    && let Some((_, op_id)) = origin.filter(|(c, _)| c == id)
                {
                    peer.fail(op_id, error.clone());
                    continue;
                }
                if matches!(
                    event,
                    Event::Meta { .. } | Event::Composer { .. } | Event::Settings(_)
                ) && let Some((client, op_id)) = origin.filter(|(c, _)| c == id)
                {
                    self.rev += 1;
                    let op = Operation {
                        daemon_epoch: peer.epoch.clone(),
                        origin_client: client,
                        op_id,
                        rev: self.rev,
                    };
                    broadcast.push((event, op));
                } else {
                    peer.event(event, None);
                }
            }
        }
        for (event, op) in broadcast {
            for peer in self.peers.values_mut() {
                peer.event(event.clone(), Some(op.clone()));
            }
        }
    }

    fn ui(&mut self, conn: ConnId, frame: ClientFrame, size: usize) {
        let Some(peer) = self.peers.get_mut(&conn) else {
            return;
        };
        match frame {
            ClientFrame::Barrier { op_id } => peer.send(ServerFrame::Ack { op_id }),
            ClientFrame::Ping(nonce) => peer.send(ServerFrame::Pong(nonce)),
            ClientFrame::Detach => {
                let reply = peer.reply.clone();
                self.peers.remove(&conn);
                self.step(Input::Gone { conn });
                reply.try_send(ServerFrame::Detached).ok();
            }
            ClientFrame::AckReturned { session, prompts } => {
                if let Err(e) = self.host.engine.acknowledge(&session, &prompts) {
                    peer.send(ServerFrame::Error {
                        op_id: None,
                        message: e.to_string(),
                    });
                }
            }
            ClientFrame::StopSessions { op_id, sessions } => {
                for session in peer.begin_stop(&self.host.engine, op_id, sessions) {
                    self.step(Input::Ui {
                        chat: Box::new(UiChat {
                            conn,
                            session,
                            window: String::new(),
                            command: ChatCommand::Close { force: true },
                        }),
                        picks: None,
                    });
                }
            }
            ClientFrame::Command { op_id, command } => {
                let mut command = command.0;
                if !peer.resolve(&mut command) {
                    return peer.fail(op_id, "stale request".into());
                }
                if let Command::Chat {
                    session,
                    window,
                    command,
                } = command
                {
                    if matches!(
                        command,
                        ChatCommand::Send { .. } | ChatCommand::Answer { .. }
                    ) && !peer.client.has_window(&window)
                    {
                        return peer.fail(op_id, "the sending window is not attached".into());
                    }
                    let hosts = self.host.engine.hosts();
                    let session = hosts.current(&session);
                    if matches!(command, ChatCommand::Send { .. }) && hosts.deleting(&session) {
                        return peer.fail(op_id, ccm_core::hosts::DELETING.into());
                    }
                    let existing = self.machine.session(session.as_str());
                    let mut picks = None;
                    if matches!(command, ChatCommand::Send { .. })
                        && existing.is_none_or(|s| !s.warm())
                        && let Some((provider, cwd, selection)) = hosts.admission(&session)
                    {
                        picks = Some(selection);
                        hosts.set_env(
                            &session,
                            crate::machine::session_env(
                                session.as_str(),
                                existing.and_then(|s| s.parent.as_deref()),
                            ),
                        );
                        self.step(Input::Known {
                            session: session.as_str().into(),
                            provider,
                            cwd,
                        });
                    }
                    self.step(Input::Ui {
                        chat: Box::new(UiChat {
                            conn,
                            session,
                            window,
                            command,
                        }),
                        picks,
                    });
                } else if !peer.client.received(command, size) {
                    peer.disconnect();
                    return;
                }
                self.answers(Some((conn, op_id)));
                self.pump(Some(conn));
                if let Some(peer) = self.peers.get(&conn) {
                    peer.send(ServerFrame::Ack { op_id });
                }
            }
            ClientFrame::Hello(_) | ClientFrame::Attach(_) => peer.send(ServerFrame::Error {
                op_id: None,
                message: "already attached".into(),
            }),
        }
    }

    fn step(&mut self, input: Input) {
        let effects = self.machine.step(self.clock.now(), input);
        self.execute(effects);
    }

    pub fn execute(&mut self, effects: Vec<Effect>) {
        let now = self.clock.epoch_ms();
        for effect in effects {
            match effect {
                Effect::Reply {
                    conn,
                    response,
                    last,
                } => self.reply(conn, response, last),
                Effect::Watch {
                    conn,
                    session,
                    kind,
                    text,
                } => {
                    let line = WatchLine {
                        at_ms: now,
                        session,
                        kind,
                        text,
                    };
                    self.reply(conn, Response::Watch(line), false);
                }
                Effect::Ui(chat) => {
                    let UiChat {
                        conn,
                        session,
                        window,
                        command,
                    } = *chat;
                    if let Some(peer) = self.peers.get_mut(&conn) {
                        peer.client.send(Command::Chat {
                            session,
                            window,
                            command,
                        });
                    }
                }
                Effect::Host(cmd) => self.host.execute(cmd),
                Effect::Journal { session, entry } => {
                    if let Err(err) = self.journal.append(&session, now, entry) {
                        eprintln!("ccm-orch: journaling {session}: {err}");
                    }
                }
                Effect::JournalRekey { from, to } => {
                    if let Err(err) = self.journal.rekey(&from, &to, now) {
                        eprintln!("ccm-orch: moving {from}'s journal to {to}: {err}");
                    }
                }
                Effect::Exit => {}
            }
        }
        self.sync_index();
    }

    fn reply(&mut self, conn: ConnId, mut response: Response, last: bool) {
        if let Response::Waited(report) = &mut response {
            for s in &mut report.sessions {
                if let Some(turn) = disk::last_prompt_turn(&self.roots, &s.session) {
                    s.read = format!("ccm session read {} --from {turn}", s.session);
                }
            }
        }
        let Some(tx) = self.replies.get(&conn) else {
            return;
        };
        if tx
            .send(Reply {
                line: line(&response),
                last,
            })
            .is_err()
            || last
        {
            self.replies.remove(&conn);
        }
    }

    /// A request, with every session it names that the machine does not know found on disk first.
    fn request(&mut self, conn: ConnId, envelope: Envelope) {
        let Envelope {
            build: _,
            protocol_min,
            protocol_max,
            roots,
            mut request,
        } = envelope;
        if protocol_min.max(crate::protocol::LINE_MIN) > protocol_max.min(crate::protocol::LINE_MAX)
        {
            return self.reply(conn, Response::error("incompatible CCM protocol"), true);
        }
        match roots {
            Some(roots) if *roots != self.cfg.session_roots() => {
                return self.reply(conn, Response::error(
                    "the running daemon uses different session roots. Set CCM_ORCH_RUNTIME_DIR to a separate directory for this environment"
                ), true);
            }
            None if !matches!(request, Request::Hello) => {
                return self.reply(conn, Response::error(
                    "this client did not send its session roots. Update ccm or set CCM_ORCH_RUNTIME_DIR to a separate directory"
                ), true);
            }
            _ => {}
        }
        if matches!(request, Request::Ls) {
            let listing = self.listing();
            return self.reply(conn, Response::Listing(listing), true);
        }
        for id in named(&mut request) {
            if self.machine.session(id).is_some() {
                continue;
            }
            // The machine matches ids exactly, so the reader is where a prefix resolves: its refusal (no such session,
            // or a prefix several sessions share) is the caller's answer.
            match disk::find(&self.roots, id) {
                Ok(found) => {
                    id.clone_from(&found.session);
                    if self.machine.session(id).is_none() {
                        self.step(Input::Known {
                            session: found.session,
                            provider: found.provider,
                            cwd: found.cwd,
                        });
                    }
                }
                Err(why) => return self.reply(conn, Response::error(why), true),
            }
        }
        if let Some(refusal) = self.refusal(&request) {
            return self.reply(conn, refusal, true);
        }
        let minted = matches!(request, Request::Spawn { .. }).then(uuid);
        self.step(Input::Request {
            conn,
            request,
            minted,
        });
    }

    /// What must be refused before the machine sees it: a spawn in a folder that is not there, and a send that would
    /// resume a session another process (the app) hosts now.
    fn refusal(&self, request: &Request) -> Option<Response> {
        if let Request::Send { session, .. } = request
            && let Ok(id) = ccm_domain::SessionId::new(self.machine.current(session))
            && self.host.engine.hosts().deleting(&id)
        {
            return Some(Response::error(ccm_core::hosts::DELETING));
        }
        match request {
            Request::Spawn { cwd, .. } if !std::path::Path::new(cwd).is_dir() => {
                Some(Response::error(format!("{cwd} is not a folder")))
            }
            Request::Send { session, .. }
                if self.machine.session(session).is_some_and(|s| !s.warm()) =>
            {
                // A cold session's lock is never this daemon's: whoever holds it runs a CLI on it now.
                let held =
                    crate::lock::sessions(&self.cfg).holder(self.machine.current(session))?;
                Some(Response::error(format!(
                    "session {session} is live in {} (pid {}); close it there first",
                    held.owner, held.pid
                )))
            }
            _ => None,
        }
    }

    fn listing(&self) -> Listing {
        let mut sessions = rows(self.machine.sessions(), self.clock.now());
        let mut worker_bytes = 0;
        for row in &mut sessions {
            row.rss_bytes = self
                .host
                .pgid(&row.session)
                .and_then(ccm_core::process::group_footprint);
            worker_bytes += row.rss_bytes.unwrap_or(0);
            row.branch = ccm_core::store::branch_of(std::path::Path::new(&row.cwd));
        }
        Listing {
            sessions,
            worker_bytes,
            free_disk_bytes: disk::free_bytes(&self.cfg.state_dir),
            offline: false,
        }
    }

    /// Rewrites the live-hosting index when the warm sessions changed.
    fn sync_index(&mut self) {
        let sessions = self
            .machine
            .sessions()
            .filter(|s| s.warm())
            .map(|s| Live {
                session: s.id.clone(),
                provider: s.provider,
                state: s.state,
                pgid: self.host.pgid(&s.id),
            })
            .collect();
        let index = Index {
            pid: std::process::id(),
            sessions,
        };
        if self.index.as_ref() != Some(&index) {
            if let Err(err) = self.journal.write_index(&index) {
                eprintln!("ccm-orch: writing the live index: {err}");
            }
            self.index = Some(index);
        }
    }

    /// Ends every host, empties the index, stops accepting and removes the socket.
    fn finish(mut self) {
        self.host.shutdown();
        self.journal
            .write_index(&Index {
                pid: std::process::id(),
                sessions: Vec::new(),
            })
            .ok();
        self.stop.store(true, Ordering::SeqCst);
        ccm_core::transport::local::connect_socket(&self.cfg.socket()).ok();
        if let Some(accepting) = self.accepting.take() {
            accepting.join().ok();
        }
        std::fs::remove_file(self.cfg.socket()).ok();
        // Replies still owed (a watch) end with the daemon.
        self.replies.clear();
    }
}

/// The session ids a request names, to resolve in place.
fn named(request: &mut Request) -> Vec<&mut String> {
    match request {
        Request::Send { session, .. }
        | Request::Answer { session, .. }
        | Request::Stop { session } => vec![session],
        Request::Wait(spec) => spec.sessions.iter_mut().collect(),
        Request::Close { sessions, .. } | Request::Watch { sessions, .. } => {
            sessions.iter_mut().collect()
        }
        Request::Hello | Request::Spawn { .. } | Request::Ls => Vec::new(),
    }
}

/// A fresh session id: a v4 UUID, the form Claude's `--session-id` takes.
fn uuid() -> String {
    ccm_core::hosts::new_prompt_id().0
}
