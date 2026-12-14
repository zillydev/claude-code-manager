//! The daemon's loop: one thread owns the machine. It feeds the machine every request, every hosts event and every
//! deadline (blocking only as long as the clock allows before the next one), and carries out what the machine says:
//! replies, host commands, journal entries. What needs a file first (a session it never hosted, a cold session's lock,
//! `ls`'s memory and disk) it reads here, so the machine stays pure.

use std::collections::BTreeMap;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;

use ccm_core::session_lock::SessionLock;
use claude_code_manager_core::store::paths::Roots;

use super::conn::{Msg, Reply};
use super::disk;
use super::host::{Host, Reduce};
use crate::clock::Clock;
use crate::config::OrchConfig;
use crate::journal::{Index, Journal, Live};
use crate::machine::{ConnId, Effect, Input, Machine, rows};
use crate::protocol::{Envelope, Listing, Request, Response, line};

pub struct Daemon {
    cfg: OrchConfig,
    clock: Arc<dyn Clock>,
    machine: Machine,
    host: Host,
    journal: Journal,
    roots: Roots,
    replies: BTreeMap<ConnId, Sender<Reply>>,
    index: Option<Index>,
    reduce: Reduce,
    _held: SessionLock,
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
        held: SessionLock,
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
            index: None,
            reduce: Reduce::default(),
            _held: held,
            stop,
            accepting: Some(accepting),
        }
    }

    pub fn run(mut self, rx: &Receiver<Msg>) {
        loop {
            self.pump();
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
                Some(Msg::Gone { conn }) => {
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
    fn pump(&mut self) {
        loop {
            let events = self.host.drain();
            if events.is_empty() {
                return;
            }
            for event in events {
                for input in self.reduce.inputs(event) {
                    self.step(input);
                }
            }
        }
    }

    fn step(&mut self, input: Input) {
        let effects = self.machine.step(self.clock.now(), input);
        self.execute(effects);
    }

    pub fn execute(&mut self, effects: Vec<Effect>) {
        let now = self.clock.now();
        for effect in effects {
            match effect {
                Effect::Reply {
                    conn,
                    response,
                    last,
                } => self.reply(conn, response, last),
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
            build,
            roots,
            mut request,
        } = envelope;
        // A legacy hello can retire an idle daemon, but no verb may use unverified stores.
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
            build,
            request,
            minted,
        });
    }

    /// What must be refused before the machine sees it: a spawn in a folder that is not there, and a send that would
    /// resume a session another process (the app) hosts now.
    fn refusal(&self, request: &Request) -> Option<Response> {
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
            row.parent = row
                .parent
                .as_deref()
                .map(|p| self.machine.current(p).to_owned());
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
        UnixStream::connect(self.cfg.socket()).ok();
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
