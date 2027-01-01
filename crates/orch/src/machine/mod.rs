//! The daemon's pure state machine. Every input is typed (a client's verb, a host's fact, a tick) and comes with the
//! `now` its caller read from the injected `Clock`; every output is a typed `Effect` the daemon carries out (a reply,
//! a host command, a journal entry, its own exit). Nothing here touches a file, a socket, a process or a clock
//! (checks.toml's orch-machine-pure), so its invariants are tested in microseconds on virtual time.
//!
//! Waits are level-triggered: after every input each waiter is checked against the sessions as they stand now, so a
//! `wait` issued after a turn ended answers at once, and one re-issued after a caller's own timeout never misses the
//! end it slept through.

mod answer;
mod facts;
mod lifecycle;
mod record;
mod recovery;
mod report;
pub mod session;
mod verbs;
mod wait;

use std::collections::{BTreeMap, BTreeSet};

use ccm_domain::backend::chat::{Applied, ChatCommand, SendMode};
use ccm_domain::backend::request::RequestAnswer;
use ccm_domain::session::Provider;

use crate::config::Timers;
use crate::protocol::{Request, Response, Wake, WatchKind};

pub use answer::{card_view, resolve as resolve_answer};
pub(crate) use record::Histories;
pub use record::{Entry, Record, Recovered, fold};
pub use report::listing;
pub use session::{Fact, Outcome, Session, stoppable};
pub use wait::Waiter;

/// Milliseconds on the daemon's clock.
pub type Millis = u64;

/// A client connection, numbered by the daemon.
pub type ConnId = u64;

#[derive(Clone, Debug, PartialEq)]
pub struct UiChat {
    pub conn: ConnId,
    pub session: ccm_domain::SessionId,
    pub window: String,
    pub command: ChatCommand,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    /// A verb. A `spawn` carries the id the daemon minted for it; a session the machine does not know is first entered
    /// with `Known`.
    Request {
        conn: ConnId,
        request: Request,
        minted: Option<String>,
    },
    Presence {
        attached: bool,
        pending: bool,
    },
    Ui {
        chat: Box<UiChat>,
        picks: Option<Applied>,
    },
    /// Cold admission, including a new provider selected after a failed first launch.
    Known {
        session: String,
        provider: Provider,
        cwd: String,
    },
    /// A fork `conn` asked for is made: nothing runs it yet.
    Forked {
        conn: ConnId,
        fork: Box<Forked>,
    },
    /// What the daemon's journal held at its start.
    Recovered(Vec<Recovered>),
    Host {
        session: String,
        fact: Fact,
    },
    /// The CLI named the session `to` (Agy, Codex, OpenCode): it goes by `to` from now on.
    Rekeyed {
        from: String,
        to: String,
    },
    /// Time passed; deadlines are checked.
    Tick,
    /// A client went away: its wait or watch is dropped.
    Gone {
        conn: ConnId,
    },
}

/// A session a fork made, and what its first `send` starts it with.
#[derive(Clone, Debug, PartialEq)]
pub struct Forked {
    pub session: String,
    pub from: String,
    pub provider: Provider,
    pub cwd: String,
    /// What the last reply it keeps ran on: no CLI resumes a fork on its source's.
    pub model: Option<String>,
    pub effort: Option<String>,
    pub parent: Option<String>,
    pub turn: usize,
    pub turn_id: String,
    pub repairs: Vec<String>,
}

/// What the machine tells the daemon to do, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Reply {
        conn: ConnId,
        response: Response,
        last: bool,
    },
    Watch {
        conn: ConnId,
        session: String,
        kind: WatchKind,
        text: String,
    },
    Host(HostCmd),
    Ui(Box<UiChat>),
    Journal {
        session: String,
        entry: Entry,
    },
    /// The journal of `from` continues under `to`.
    JournalRekey {
        from: String,
        to: String,
    },
    /// No host is live and none is wanted: the daemon exits.
    Exit,
}

/// What the daemon asks ccm-core's `Hosts` to do.
#[derive(Clone, Debug, PartialEq)]
pub enum HostCmd {
    /// A new session under `session`, its settings and environment set, then its first prompt.
    Start {
        session: String,
        provider: Provider,
        cwd: String,
        model: Option<String>,
        effort: Option<String>,
        env: Vec<(String, String)>,
        prompt: String,
    },
    /// A cold session resumes by id with this prompt.
    Resume {
        session: String,
        provider: Provider,
        cwd: String,
        model: Option<String>,
        effort: Option<String>,
        /// As `Start`'s: the worker's own session and its parent, which a fresh process must hear again.
        env: Vec<(String, String)>,
        prompt: String,
    },
    /// A prompt to a warm host, sent as `mode` says should a turn run.
    Send {
        session: String,
        prompt: String,
        mode: SendMode,
        model: Option<String>,
        effort: Option<String>,
    },
    Answer {
        session: String,
        request: String,
        answer: RequestAnswer,
    },
    Stop {
        session: String,
    },
    /// Ends one of the session's background tasks, by the CLI's id.
    StopTask {
        session: String,
        task: String,
    },
    Close {
        session: String,
    },
}

pub use ccm_domain::session::{PARENT_ENV, SESSION_ENV};

pub fn session_env(
    id: &str,
    parent: Option<&str>,
    automation: Option<&crate::protocol::Attempt>,
) -> Vec<(String, String)> {
    [(SESSION_ENV.to_owned(), id.to_owned())]
        .into_iter()
        .chain(automation.into_iter().flat_map(|a| a.env()))
        .chain(parent.map(|p| (PARENT_ENV.to_owned(), p.to_owned())))
        .collect()
}

struct Watcher {
    conn: ConnId,
    sessions: Vec<String>,
    tools_only: bool,
}

/// A `spawn` waiting for its CLI's handshake.
struct Spawning {
    conn: ConnId,
    deadline: Millis,
}

/// A `close` waiting for its hosts to exit, so the session locks are free when it answers.
struct Closing {
    conn: ConnId,
    sessions: Vec<String>,
}

pub struct Machine {
    timers: Timers,
    build: String,
    sessions: BTreeMap<String, Session>,
    /// The id each rekeyed session had, to the one it goes by now.
    forwards: BTreeMap<String, String>,
    waiters: Vec<Waiter>,
    watchers: Vec<Watcher>,
    spawning: BTreeMap<String, Spawning>,
    closing: Vec<Closing>,
    /// Refused spawns whose session is gone and whose host has not exited yet: a close waits on these too.
    ending: BTreeSet<String>,
    held: bool,
    /// Since when no host has been warm, for the daemon's own idle exit.
    empty_since: Option<Millis>,
    exited: bool,
}

impl Machine {
    pub fn new(timers: Timers, build: String, now: Millis) -> Machine {
        Machine {
            timers,
            build,
            sessions: BTreeMap::new(),
            forwards: BTreeMap::new(),
            waiters: Vec::new(),
            watchers: Vec::new(),
            spawning: BTreeMap::new(),
            closing: Vec::new(),
            ending: BTreeSet::new(),
            held: false,
            empty_since: (!timers.persist).then_some(now),
            exited: false,
        }
    }

    pub fn step(&mut self, now: Millis, input: Input) -> Vec<Effect> {
        let mut out = Vec::new();
        match input {
            Input::Request {
                conn,
                request,
                minted,
            } => {
                self.request(conn, request, minted, now, &mut out);
            }
            Input::Presence { attached, pending } => self.held = attached || pending,
            Input::Ui { chat, picks } => self.ui(*chat, picks, now, &mut out),
            Input::Known {
                session,
                provider,
                cwd,
            } => {
                let old = self.sessions.get(&session);
                if old.is_none_or(|s| !s.warm() && (s.provider != provider || s.cwd != cwd)) {
                    let parent = old.and_then(|s| s.parent.clone());
                    let entry = Entry::Known {
                        provider,
                        cwd: cwd.clone(),
                    };
                    out.push(Effect::Journal {
                        session: session.clone(),
                        entry,
                    });
                    let mut admitted = Session::new(session.clone(), provider, cwd, now);
                    admitted.automation = old.and_then(|s| s.automation.clone());
                    admitted.parent = parent;
                    self.sessions.insert(session, admitted);
                }
            }
            Input::Forked { conn, fork } => self.forked(conn, *fork, now, &mut out),
            Input::Recovered(found) => self.recover(found, &mut out),
            Input::Host { session, fact } => self.fact(&session, fact, now, &mut out),
            Input::Rekeyed { from, to } => self.rekey(&from, &to, &mut out),
            Input::Tick => self.tick(now, &mut out),
            Input::Gone { conn } => {
                self.waiters.retain(|w| w.conn != conn);
                self.closing.retain(|c| c.conn != conn);
                self.watchers.retain(|w| w.conn != conn);
            }
        }
        self.settle(now, &mut out);
        out
    }

    /// The id `session` goes by now.
    pub fn current<'a>(&'a self, session: &'a str) -> &'a str {
        current(&self.forwards, session)
    }

    pub fn session(&self, session: &str) -> Option<&Session> {
        self.sessions.get(self.current(session))
    }

    pub fn sessions(&self) -> impl Iterator<Item = &Session> {
        self.sessions.values()
    }

    pub(crate) fn working(&self) -> impl Iterator<Item = &Session> {
        self.sessions()
            .filter(|s| s.state.busy() || self.spawning.contains_key(&s.id))
    }

    pub fn exited(&self) -> bool {
        self.exited
    }

    /// Answers every waiter whose sessions now say enough, and notes whether any host is warm.
    fn settle(&mut self, now: Millis, out: &mut Vec<Effect>) {
        let waiters = std::mem::take(&mut self.waiters);
        for waiter in waiters {
            match waiter.check(&self.sessions, &self.forwards, self.timers.quiet_ms, now) {
                Some(woke) => {
                    for (id, wake) in &woke {
                        self.delivered(id, *wake, now);
                    }
                    let response =
                        Response::Waited(report::wait_report(&woke, &self.sessions, now));
                    out.push(Effect::Reply {
                        conn: waiter.conn,
                        response,
                        last: true,
                    });
                }
                None => self.waiters.push(waiter),
            }
        }
        let warm = self.timers.persist
            || self.held
            || self.sessions.values().any(Session::warm)
            || !self.spawning.is_empty();
        match (warm, self.empty_since) {
            (true, _) => self.empty_since = None,
            (false, None) => self.empty_since = Some(now),
            (false, Some(_)) => {}
        }
    }

    /// A report went out: its notes wake no later wait, and a quiet warning waits a whole interval before the next.
    fn delivered(&mut self, id: &str, wake: Wake, now: Millis) {
        let Some(s) = self.sessions.get_mut(id) else {
            return;
        };
        if wake == Wake::Note {
            s.notes.iter_mut().for_each(|n| n.delivered = true);
        }
        if wake == Wake::Quiet {
            s.quiet_alerted = Some(now);
        }
    }

    /// Whether any session's host must stay: a turn, a question or background work.
    fn busy(&self) -> bool {
        self.sessions.values().any(|s| s.state.busy()) || !self.spawning.is_empty()
    }
}

fn current<'a>(forwards: &'a BTreeMap<String, String>, session: &'a str) -> &'a str {
    let mut id = session;
    // A longer walk revisits a key. Ignore the entire cyclic path.
    for _ in 0..=forwards.len() {
        let Some(next) = forwards.get(id) else {
            return id;
        };
        id = next;
    }
    session
}

#[cfg(test)]
mod tests;
