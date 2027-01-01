//! L1: the machine on a `VirtualClock`, input by input. Every timer (quiet, idle TTL, stop grace, handshake, the
//! daemon's exit) is reached by advancing virtual time, so the whole module runs in milliseconds.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod answer;
mod fork;
mod props;
mod recovery;
mod settings;
mod timers;
mod until;
mod verbs;

use std::collections::BTreeMap;

use ccm_domain::backend::chat::ModelChoice;
use ccm_domain::backend::request::{
    Permission, PermissionKind, PermissionOption, Question, QuestionOption, RequestBody,
    RequestCard, RequestSource,
};
use ccm_domain::session::Provider;

use super::{ConnId, Effect, Fact, HostCmd, Input, Machine, Millis, Record, Recovered, fold};
use crate::clock::{Clock, VirtualClock};
use crate::config::Timers;
use crate::protocol::{AnswerSpec, Request, Response, State, WaitReport, WaitSpec, Wake};

pub const MIN: Millis = 60_000;

/// A machine, its virtual clock and every effect it made, oldest first.
pub struct Rig {
    pub m: Machine,
    pub clock: VirtualClock,
    pub effects: Vec<Effect>,
    next_conn: ConnId,
    next_id: u64,
}

impl Rig {
    pub fn new() -> Rig {
        let clock = VirtualClock::new();
        Rig {
            m: Machine::new(Timers::default(), "build-a".into(), clock.now()),
            clock,
            effects: Vec::new(),
            next_conn: 1,
            next_id: 1,
        }
    }

    pub fn input(&mut self, input: Input) -> Vec<Effect> {
        let effects = self.m.step(self.clock.now(), input);
        self.effects.extend(effects.clone());
        effects
    }

    pub fn request(&mut self, request: Request) -> ConnId {
        let conn = self.next_conn;
        self.next_conn += 1;
        let minted = matches!(request, Request::Spawn { .. }).then(|| {
            self.next_id += 1;
            format!("minted-{}", self.next_id)
        });
        self.input(Input::Request {
            conn,
            request,
            minted,
        });
        conn
    }

    /// Moves time on by `ms` and ticks, as the daemon's loop does when its deadline passes.
    pub fn advance(&mut self, ms: Millis) -> Vec<Effect> {
        self.clock.advance(ms);
        self.input(Input::Tick)
    }

    pub fn fact(&mut self, session: &str, fact: Fact) -> Vec<Effect> {
        self.input(Input::Host {
            session: session.into(),
            fact,
        })
    }

    /// A spawned session whose CLI shook hands (and named it `native`, when given), its first turn running.
    pub fn spawned(&mut self, provider: Provider, native: Option<&str>) -> String {
        let conn = self.request(Request::Spawn {
            automation: None,
            provider,
            cwd: "/w".into(),
            prompt: "go".into(),
            model: None,
            effort: None,
            parent: None,
        });
        let minted = self.started().unwrap();
        self.fact(
            &minted,
            Fact::Info {
                native: native.map(str::to_owned),
                models: Vec::new(),
            },
        );
        match self.replies(conn).as_slice() {
            [Response::Spawned { session, .. }] => session.clone(),
            other => panic!("no spawn reply: {other:?}"),
        }
    }

    /// The session of the last `Start` or `Resume` host command.
    pub fn started(&self) -> Option<String> {
        self.effects.iter().rev().find_map(|e| match e {
            Effect::Host(HostCmd::Start { session, .. } | HostCmd::Resume { session, .. }) => {
                Some(session.clone())
            }
            _ => None,
        })
    }

    pub fn replies(&self, conn: ConnId) -> Vec<Response> {
        self.effects
            .iter()
            .filter_map(|e| {
                if let Effect::Reply {
                    conn: c, response, ..
                } = e
                {
                    (*c == conn).then(|| response.clone())
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn report(&self, conn: ConnId) -> Option<WaitReport> {
        self.replies(conn).into_iter().find_map(|r| {
            if let Response::Waited(w) = r {
                Some(w)
            } else {
                None
            }
        })
    }

    pub fn wait(&mut self, sessions: &[&str], edit: impl FnOnce(&mut WaitSpec)) -> ConnId {
        let mut spec = WaitSpec {
            sessions: sessions.iter().map(|s| (*s).to_owned()).collect(),
            ..WaitSpec::default()
        };
        edit(&mut spec);
        self.request(Request::Wait(spec))
    }

    /// The wakes of `conn`'s report, by session.
    pub fn wakes(&self, conn: ConnId) -> Option<(i32, Vec<Wake>)> {
        self.report(conn)
            .map(|r| (r.code, r.sessions.iter().map(|s| s.wake).collect()))
    }

    pub fn closes(&self, session: &str) -> usize {
        self.effects
            .iter()
            .filter(|e| matches!(e, Effect::Host(HostCmd::Close { session: s }) if s == session))
            .count()
    }

    pub fn exits(&self) -> usize {
        self.effects
            .iter()
            .filter(|e| matches!(e, Effect::Exit))
            .count()
    }

    pub fn recovered(&self) -> Vec<Recovered> {
        let mut journals: BTreeMap<String, Vec<Record>> = BTreeMap::new();
        for e in &self.effects {
            let (session, entry) = match e {
                Effect::Journal { session, entry } => (session, entry.clone()),
                Effect::JournalRekey { from, to } => {
                    let history = journals.remove(from).unwrap();
                    journals.insert(to.clone(), history);
                    (to, super::Entry::RekeyedFrom { from: from.clone() })
                }
                _ => continue,
            };
            journals
                .entry(session.clone())
                .or_default()
                .push(Record { at_ms: 0, entry });
        }
        fold(journals)
    }

    pub fn state(&self, session: &str) -> State {
        self.m.session(session).map(|s| s.state).unwrap_or_default()
    }

    pub fn ended(&mut self, session: &str, text: &str) {
        self.fact(
            session,
            Fact::TurnEnded {
                ok: true,
                interrupted: false,
                text: Some(text.into()),
            },
        );
    }
}

pub fn send(session: &str, prompt: &str, now: bool) -> Request {
    Request::Send {
        session: session.into(),
        prompt: prompt.into(),
        now,
        model: None,
        effort: None,
    }
}

pub fn exit(closed: bool) -> Fact {
    Fact::Exit {
        closed,
        at_start: false,
        why: Some("exit 1".into()),
    }
}

pub fn question(id: &str) -> RequestCard {
    let option = |v: &str| QuestionOption {
        value: v.into(),
        label: v.into(),
        description: None,
        preview: None,
    };
    let q = Question {
        key: "Which db?".into(),
        header: None,
        text: "Which db?".into(),
        options: vec![option("sqlite"), option("postgres")],
        multi_select: false,
        other: None,
        secret: false,
    };
    RequestCard::new(
        id,
        RequestSource::ClaudeQuestion,
        RequestBody::Questions { questions: vec![q] },
        None,
    )
}

pub fn permission(id: &str) -> RequestCard {
    let option = |id: &str, kind| PermissionOption {
        id: id.into(),
        label: id.into(),
        kind,
        warning: None,
    };
    let body = Permission {
        tool: "Bash".into(),
        summary: "rm -rf build".into(),
        input_json: "{}".into(),
        reason: None,
        default_deny: false,
        options: vec![
            option("allow", PermissionKind::AllowOnce),
            option("deny", PermissionKind::RejectOnce),
        ],
    };
    RequestCard::new(
        id,
        RequestSource::ClaudePermission,
        RequestBody::Permission(body),
        None,
    )
}

pub fn model(id: &str, efforts: &[&str]) -> ModelChoice {
    ModelChoice {
        id: id.into(),
        label: id.into(),
        efforts: efforts.iter().map(|e| (*e).to_owned()).collect(),
        vendor: None,
        description: None,
        resolved: None,
        default_effort: None,
        fast_description: None,
        default_fast: None,
    }
}

pub fn choose(picks: &[&str]) -> AnswerSpec {
    AnswerSpec::Choose {
        picks: picks.iter().map(|p| (*p).to_owned()).collect(),
    }
}
