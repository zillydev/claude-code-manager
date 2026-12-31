//! One thread owns the machine and handles I/O for its effects. The wall time shared by a journal entry and its
//! watch lines is independent of the monotonic deadline that woke the loop.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;

use claude_code_manager_core::store::paths::Roots;

use super::conn::{Msg, Reply};
use super::disk;
use super::endpoint::{Endpoint, Lost};
use super::host::{Host, Reduce};
use super::ui::Peer;
use crate::clock::Clock;
use crate::config::OrchConfig;
use crate::journal::{Index, Journal};
use crate::lock::DaemonLocks;
use crate::machine::{ConnId, Effect, Entry, Input, Machine, Millis, UiChat};
use crate::protocol::{Response, WatchLine, line};

mod reload;
mod requests;
use ccm_domain::{
    Command, Event,
    backend::{ChatCommand, ChatEvent, wire::*},
};

/// How often a daemon checks that clients still find its socket, which nothing tells it.
const LOOK_MS: Millis = 5_000;

pub struct Daemon {
    cfg: OrchConfig,
    clock: Arc<dyn Clock>,
    machine: Machine,
    scheduler: crate::scheduler::Scheduler,
    host: Host,
    journal: Journal,
    roots: Roots,
    replies: BTreeMap<ConnId, Sender<Reply>>,
    reservations: BTreeMap<ConnId, ccm_core::hosts::WorkspaceReservation>,
    peers: BTreeMap<ConnId, Peer>,
    rev: u64,
    index: Option<Index>,
    reduce: Reduce,
    reload: Option<ConnId>,
    watches: BTreeMap<ConnId, String>,
    gap: reload::Gap,
    restoring: BTreeMap<String, ccm_domain::backend::shim::ShimHello>,
    held: DaemonLocks,
    pub(super) listening: Option<(Endpoint, JoinHandle<()>)>,
    /// When the socket file is next looked at.
    look_at: Millis,
    lost: Option<Lost>,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        // A failed startup must leave any shims already attached available for the next daemon.
        self.host.engine.detach_for_reload();
    }
}

impl Daemon {
    pub fn new(
        cfg: OrchConfig,
        clock: Arc<dyn Clock>,
        machine: Machine,
        scheduler: crate::scheduler::Scheduler,
        host: Host,
        journal: Journal,
        held: DaemonLocks,
    ) -> Daemon {
        let roots = disk::roots(&cfg);
        let look_at = clock.now().saturating_add(LOOK_MS);
        Daemon {
            cfg,
            clock,
            machine,
            scheduler,
            host,
            journal,
            roots,
            replies: BTreeMap::new(),
            reservations: BTreeMap::new(),
            peers: BTreeMap::new(),
            rev: 0,
            index: None,
            reduce: Reduce::default(),
            reload: None,
            watches: BTreeMap::new(),
            gap: reload::Gap::default(),
            restoring: BTreeMap::new(),
            held,
            listening: None,
            look_at,
            lost: None,
        }
    }

    pub fn run(&mut self, rx: &Receiver<Msg>) -> Result<(), String> {
        #[cfg(test)]
        super::tests::inject_panic();
        loop {
            self.pump(None);
            if self.machine.exited() || self.unreachable() {
                break;
            }
            let deadline = self
                .machine
                .next_deadline()
                .into_iter()
                .chain([self.look_at])
                .min();
            let wait = self.clock.wait_budget(deadline);
            let msg = match self.scheduler.budget(&*self.clock, wait) {
                None => rx.recv().ok(),
                Some(budget) => match rx.recv_timeout(budget) {
                    Ok(msg) => Some(msg),
                    Err(RecvTimeoutError::Timeout) => Some(Msg::Wake),
                    Err(RecvTimeoutError::Disconnected) => None,
                },
            };
            match msg {
                None => return Err("daemon input disconnected".into()),
                Some(Msg::Shutdown) => break,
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
                    self.watches.remove(&conn);
                    self.reservations.remove(&conn);
                    self.step(Input::Gone { conn });
                }
                Some(Msg::Request {
                    conn,
                    envelope,
                    reply,
                }) => {
                    self.replies.insert(conn, reply);
                    self.request(conn, envelope);
                    if self.reload.is_some() {
                        break;
                    }
                }
            }
            self.step(Input::Presence {
                attached: !self.peers.is_empty(),
                pending: self.host.engine.pending() || !self.reservations.is_empty(),
            });
            if self
                .machine
                .next_deadline()
                .is_some_and(|at| at <= self.clock.now())
            {
                self.step(Input::Tick);
            }
        }
        self.finish()
    }

    /// Whether no client can reach this daemon again, whatever it still hosts.
    fn unreachable(&mut self) -> bool {
        let now = self.clock.now();
        if now >= self.look_at {
            self.look_at = now.saturating_add(LOOK_MS);
            self.lost = self.listening.as_ref().and_then(|(at, _)| at.lost());
        }
        self.lost.is_some()
    }

    /// Whether every live session runs in a shim, which the next daemon can take over.
    fn detachable(&self) -> bool {
        self.machine
            .sessions()
            .all(|s| !s.warm() || s.shim_pid.is_some())
    }

    /// Feeds the machine every queued hosts event, and what those effects make the hosts say in turn.
    fn pump(&mut self, origin: Option<ConnId>) {
        loop {
            let events = self.host.engine.drain();
            if events.is_empty() {
                break;
            }
            for mut event in events {
                if let Event::Chat(env) = &event
                    && matches!(env.event, ChatEvent::Snapshot { .. })
                    && let Some(hello) = self.restoring.remove(env.session.as_str())
                {
                    self.reduce
                        .restore_text(env.session.as_str(), &hello.snapshot.stream);
                    let effects = self.machine.reconcile(&hello, self.clock.now());
                    self.execute(effects);
                    continue;
                }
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
                if matches!(command, Command::Todo { .. } | Command::LoadTodos)
                    && !peer.accepts_todos()
                {
                    return peer.fail(op_id, "todo actions require todos".into());
                }
                if matches!(command, Command::Projects(_)) && !peer.accepts_projects() {
                    return peer.fail(op_id, "project actions require projects_v2".into());
                }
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
                    let sending =
                        matches!(command, ChatCommand::Send { .. } | ChatCommand::SendNow);
                    let _starting = if let (true, Some(ctx)) =
                        (sending, existing.and_then(|s| s.automation.as_ref()))
                    {
                        match self.scheduler.resume(ctx) {
                            Ok(guard) => Some(guard),
                            Err(e) => return peer.fail(op_id, format!("{e:#}")),
                        }
                    } else {
                        None
                    };
                    let admission = sending.then(|| hosts.admission(&session)).flatten();
                    if sending {
                        let cwd = existing
                            .filter(|s| s.warm())
                            .map(|s| &s.cwd)
                            .or_else(|| admission.as_ref().map(|(_, cwd, _)| cwd))
                            .or_else(|| existing.map(|s| &s.cwd));
                        if let Some(cwd) = cwd
                            && let Err(why) = hosts.admit_session(std::path::Path::new(cwd))
                        {
                            return peer.fail(op_id, why);
                        }
                    }
                    if matches!(command, ChatCommand::Send { .. })
                        && existing.is_none_or(|s| !s.warm())
                        && let Some((provider, cwd, selection)) = admission
                    {
                        picks = Some(selection);
                        hosts.set_env(
                            &session,
                            crate::machine::session_env(
                                session.as_str(),
                                existing.and_then(|s| s.parent.as_deref()),
                                existing.and_then(|s| s.automation.as_ref()),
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
                    self.gap.record(&session, now, &entry);
                    if let Entry::Spawned {
                        parent: Some(parent),
                        ..
                    } = &entry
                        && let Err(err) =
                            self.host.engine.record_spawn_parents([(&session, parent)])
                    {
                        eprintln!("ccm-orch: recording {session}'s parent: {err}");
                    }
                    if let Err(err) = self.journal.append(&session, now, entry) {
                        eprintln!("ccm-orch: journaling {session}: {err}");
                    }
                }
                Effect::JournalRekey { from, to } => {
                    if let Some(ctx) = self
                        .machine
                        .session(&to)
                        .and_then(|s| s.automation.as_ref())
                        && let Err(e) = self.scheduler.rekey(ctx, &from, &to)
                    {
                        eprintln!("ccm: rekeying automation link: {e:#}");
                    }
                    if let Err(err) = self.host.engine.rekey_spawn_parent(&from, &to) {
                        eprintln!("ccm-orch: rekeying spawn parents {from} -> {to}: {err}");
                    }
                    if let Err(err) = self.journal.rekey(&from, &to, now) {
                        eprintln!("ccm-orch: moving {from}'s journal to {to}: {err}");
                    }
                }
                Effect::Exit => {}
            }
        }
        self.scheduler.observe(&self.machine);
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
        if matches!(response, Response::Closed { .. } | Response::Spawned { .. }) {
            self.sync_index();
        }
        let Some(tx) = self.replies.get(&conn) else {
            return;
        };
        if tx
            .send(Reply {
                line: line(&response),
                flushed: None,
                last,
            })
            .is_err()
            || last
        {
            self.replies.remove(&conn);
        }
    }

    fn finish(&mut self) -> Result<(), String> {
        self.scheduler.stop();
        if let Some((endpoint, accepting)) = self.listening.take() {
            endpoint.stop();
            accepting
                .join()
                .map_err(|_| "the accept thread panicked".to_owned())?;
            endpoint.remove();
        }
        let hosting = self.machine.sessions().any(|s| s.warm());
        let adoptable = self.lost == Some(Lost::Socket)
            && hosting
            && self.detachable()
            && self.held.current();
        if self.reload.is_some() || adoptable {
            self.handoff(self.reload);
            return self.outcome();
        }
        self.host.shutdown();
        if self.held.owns_state() {
            self.journal
                .write_index(&Index {
                    pid: std::process::id(),
                    sessions: Vec::new(),
                })
                .ok();
        }
        // Replies still owed (a watch) end with the daemon.
        self.replies.clear();
        self.outcome()
    }

    /// A service manager restarts only a daemon that failed, so a persistent one that lost its socket says it did.
    fn outcome(&self) -> Result<(), String> {
        if self.lost.is_some() && self.cfg.timers.persist {
            return Err(format!(
                "the daemon's socket {} is gone",
                self.cfg.socket().display()
            ));
        }
        Ok(())
    }
}
