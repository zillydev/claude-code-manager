//! The machine's invariants over random runs of verbs, host facts and time.

use std::collections::BTreeMap;

use ccm_domain::backend::request::RequestSource;
use ccm_domain::session::Provider;
use proptest::prelude::*;

use super::super::record::Entry;
use super::super::{Effect, Fact, Input, Outcome};
use super::{Rig, choose, question, send};
use crate::clock::Clock;
use crate::protocol::{Request, Response, State, WaitSpec, Wake};

#[derive(Clone, Debug)]
enum Op {
    Spawn(Provider),
    Handshake(u8),
    Send(u8, bool),
    Wait(Vec<u8>, bool, bool, Option<u64>),
    Fact(u8, u8),
    Answer(u8),
    Stop(u8),
    Close(u8),
    Advance(u64),
    Gone(u8),
}

/// Every provider a request can name, offered or not.
const PROVIDERS: [Provider; 4] = [
    Provider::Claude,
    Provider::Agy,
    Provider::Codex,
    Provider::OpenCode,
];

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        prop::sample::select(PROVIDERS.as_slice()).prop_map(Op::Spawn),
        (0u8..4).prop_map(Op::Handshake),
        (0u8..4, any::<bool>()).prop_map(|(s, n)| Op::Send(s, n)),
        (
            prop::collection::vec(0u8..4, 1..3),
            any::<bool>(),
            any::<bool>(),
            prop::option::of(0u64..1_200_000)
        )
            .prop_map(|(s, a, i, t)| Op::Wait(s, a, i, t)),
        host_fact().prop_map(|(s, f)| Op::Fact(s, f)),
        (0u8..4).prop_map(Op::Answer),
        (0u8..4).prop_map(Op::Stop),
        (0u8..4).prop_map(Op::Close),
        prop_oneof![Just(0u64), 0u64..120_000, 0u64..2_400_000].prop_map(Op::Advance),
        (0u8..40).prop_map(Op::Gone),
    ]
}

fn host_fact() -> impl Strategy<Value = (u8, u8)> {
    (0u8..4, 0u8..=18)
}

/// Answers the session's head card, when one is open, and names it.
fn answer_head(r: &mut Rig, session: &str) -> Option<String> {
    let s = r.m.session(session)?;
    let request = s.request_id(s.cards.first()?);
    r.request(Request::Answer {
        session: session.into(),
        request: request.clone(),
        answer: choose(&["1"]),
    });
    Some(request)
}

fn fact(kind: u8) -> Fact {
    match kind {
        0 => Fact::Running,
        1 => Fact::TurnEnded {
            ok: true,
            interrupted: false,
            text: Some("ok".into()),
        },
        2 => Fact::TurnEnded {
            ok: false,
            interrupted: false,
            text: None,
        },
        3 => Fact::Card(question("q")),
        4 => Fact::CardGone {
            request: "q".into(),
        },
        5 => Fact::Note {
            text: "fyi".into(),
            questions: Vec::new(),
        },
        6 => Fact::Background(1),
        7 => Fact::Background(0),
        8 => Fact::Tool {
            name: "Bash".into(),
        },
        9 | 10 => Fact::Exit {
            closed: kind == 10,
            at_start: false,
            why: None,
        },
        11 => {
            let mut card = question("detached");
            card.source = RequestSource::AgyInteraction;
            card.detached = true;
            Fact::Card(card)
        }
        12 => Fact::CardGone {
            request: "detached".into(),
        },
        13 | 14 => Fact::AnswerFailed {
            request: if kind == 13 { "q" } else { "detached" }.into(),
        },
        15 => Fact::Tasks(vec!["task".into()]),
        16 => Fact::Exit {
            closed: false,
            at_start: true,
            why: Some("refused".into()),
        },
        _ => Fact::Settings {
            model: Some("m3".into()),
            effort: (kind == 17).then(|| "low".into()),
        },
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    #[test]
    fn the_machine_keeps_its_invariants(ops in prop::collection::vec(op(), 1..60)) {
        let mut r = Rig::new();
        let mut ids: Vec<String> = Vec::new();
        let mut quiet_at: BTreeMap<String, u64> = BTreeMap::new();
        for op in ops {
            let seen = r.effects.len();
            let ticked = matches!(op, Op::Advance(_));
            let pick = |i: u8, ids: &[String]| ids.get(usize::from(i) % ids.len().max(1)).cloned();
            let before: BTreeMap<String, State> = r.m.sessions().map(|s| (s.id.clone(), s.state)).collect();
            let effects = match op {
                Op::Spawn(provider) => {
                    let request = Request::Spawn { automation: None, provider, cwd: "/w".into(), prompt: "go".into(), model: None, effort: None, parent: None };
                    r.request(request);
                    ids.extend(r.started());
                    Vec::new()
                }
                Op::Handshake(i) => pick(i, &ids).map(|s| r.fact(&s, Fact::Info { native: None, models: Vec::new() })).unwrap_or_default(),
                Op::Send(i, now) => { if let Some(s) = pick(i, &ids) { r.request(send(&s, "p", now)); } Vec::new() }
                Op::Wait(sessions, all, idle, timeout_ms) => {
                    let sessions: Vec<String> = sessions.iter().filter_map(|i| pick(*i, &ids)).collect();
                    if !sessions.is_empty() {
                        r.request(Request::Wait(WaitSpec { sessions, all, idle, timeout_ms, quiet_ms: None, until_done:false }));
                    }
                    Vec::new()
                }
                Op::Fact(i, f) => pick(i, &ids).map(|s| r.fact(&s, fact(f))).unwrap_or_default(),
                Op::Answer(i) => {
                    if let Some(id) = pick(i, &ids)
                        && let Some(request) = answer_head(&mut r, &id)
                    {
                        let s = r.m.session(&id).unwrap();
                        prop_assert!(s.cards.iter().all(|c| s.request_id(c) != request), "an answered card still asks");
                    }
                    Vec::new()
                }
                Op::Stop(i) => { if let Some(s) = pick(i, &ids) { r.request(Request::Stop { session: s }); } Vec::new() }
                Op::Close(i) => { if let Some(s) = pick(i, &ids) { r.request(Request::Close { sessions: vec![s], all: false }); } Vec::new() }
                Op::Advance(ms) => r.advance(ms),
                Op::Gone(conn) => r.input(Input::Gone { conn: u64::from(conn) }),
            };
            let now = r.clock.now();

            for s in r.m.sessions() {
                prop_assert_eq!(s.state == State::AwaitingInput, !s.cards.is_empty(), "open cards take priority over the turn outcome");
                if s.state == State::Running {
                    prop_assert_eq!(&s.outcome, &Outcome::None, "only an open turn can be running");
                }
                prop_assert!(s.stop_deadline.is_none() || s.state.busy(), "a Stop of a session that is quiet");
                if s.background > 0 && matches!(s.outcome, Outcome::Done | Outcome::Failed(_)) {
                    prop_assert!(matches!(s.state, State::BackgroundWork | State::AwaitingInput), "keep a settled turn's host while background work runs");
                    prop_assert!(s.reap_at(r.m.timers.idle_ttl_ms).is_none());
                }
            }
            // Level-triggered: nothing left waiting would be answered by looking again now.
            for w in &r.m.waiters {
                prop_assert!(w.check(&r.m.sessions, &r.m.forwards, r.m.timers.quiet_ms, now).is_none(), "an unanswered wait that should wake: {w:?}");
            }
            // No busy loop: after a tick the next deadline lies ahead.
            if ticked {
                prop_assert!(r.m.next_deadline().is_none_or(|d| d > now), "deadline {:?} at {now}", r.m.next_deadline());
            }
            for e in &effects {
                match e {
                    Effect::Exit => prop_assert!(!r.m.sessions().any(|s| s.warm()), "exited with a warm host"),
                    Effect::Journal { session, entry: Entry::Reaped } => {
                        prop_assert!(before.get(session).is_some_and(|s| matches!(s, State::Idle | State::Failed)), "reaped a busy host");
                    }
                    _ => {}
                }
            }
            // Quiet warnings for one session come at one instant or a whole interval apart, never in a loop.
            for e in &r.effects[seen..] {
                let Effect::Reply { response: Response::Waited(report), .. } = e else { continue };
                for s in report.sessions.iter().filter(|s| s.wake == Wake::Quiet) {
                    if let Some(prev) = quiet_at.insert(s.session.clone(), now) {
                        prop_assert!(prev == now || now - prev >= r.m.timers.quiet_ms, "quiet warnings at {prev} and {now}");
                    }
                }
            }
        }
        // Each connection gets one final reply at most.
        let mut last: BTreeMap<u64, usize> = BTreeMap::new();
        for e in &r.effects {
            if let Effect::Reply { conn, last: true, .. } = e {
                *last.entry(*conn).or_default() += 1;
            }
        }
        prop_assert!(last.values().all(|n| *n == 1), "a connection answered twice: {last:?}");
    }
}

/// One step of a run whose journal a restarted daemon then reads.
#[derive(Clone, Debug)]
enum Journaled {
    Spawn(Provider),
    Handshake(u8),
    /// A send, mid-turn with `--now` or not, overriding the model and effort or not.
    Send(u8, bool, bool),
    Fact(u8, u8),
    Answer(u8),
    Stop(u8),
    Close(u8),
    Advance(u64),
}

fn journaled() -> impl Strategy<Value = Journaled> {
    prop_oneof![
        prop::sample::select(PROVIDERS.as_slice()).prop_map(Journaled::Spawn),
        (0u8..4).prop_map(Journaled::Handshake),
        (0u8..4, any::<bool>(), any::<bool>()).prop_map(|(s, n, o)| Journaled::Send(s, n, o)),
        host_fact().prop_map(|(s, f)| Journaled::Fact(s, f)),
        (0u8..4).prop_map(Journaled::Answer),
        (0u8..4).prop_map(Journaled::Stop),
        (0u8..4).prop_map(Journaled::Close),
        prop_oneof![Just(0u64), 0u64..2_400_000].prop_map(Journaled::Advance),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    /// Recovery preserves wait outcomes, failures and launch settings for quiet sessions.
    /// Undelivered notes and queued prompts exist only in memory.
    #[test]
    fn a_restart_recovers_what_every_quiet_session_reports(ops in prop::collection::vec(journaled(), 1..50)) {
        use super::super::wait::verdict;
        use super::super::Machine;
        use crate::config::Timers;
        let mut r = Rig::new();
        let mut ids: Vec<String> = Vec::new();
        for op in ops {
            let pick = |i: u8, ids: &[String]| ids.get(usize::from(i) % ids.len().max(1)).cloned();
            match op {
                Journaled::Spawn(provider) => {
                    let model = (provider == Provider::Claude).then(|| "m1".to_owned());
                    r.request(Request::Spawn { automation: None, provider, cwd: "/w".into(), prompt: "go".into(), model, effort: None, parent: None });
                    ids.extend(r.started());
                }
                Journaled::Handshake(i) => { if let Some(s) = pick(i, &ids) { r.fact(&s, Fact::Info { native: None, models: Vec::new() }); } }
                Journaled::Send(i, now, over) => {
                    if let Some(s) = pick(i, &ids) {
                        let (model, effort) = if over { (Some("m2".to_owned()), Some("high".to_owned())) } else { (None, None) };
                        r.request(Request::Send { session: s, prompt: "p".into(), now, model, effort });
                    }
                }
                Journaled::Fact(i, f) => { if let Some(s) = pick(i, &ids) { r.fact(&s, fact(f)); } }
                Journaled::Answer(i) => { if let Some(s) = pick(i, &ids) { answer_head(&mut r, &s); } }
                Journaled::Stop(i) => { if let Some(s) = pick(i, &ids) { r.request(Request::Stop { session: s }); } }
                Journaled::Close(i) => { if let Some(s) = pick(i, &ids) { r.request(Request::Close { sessions: vec![s], all: false }); } }
                Journaled::Advance(ms) => { r.advance(ms); }
            }
        }
        let now = r.clock.now();
        let mut restarted = Machine::new(Timers::default(), "build-a".into(), now);
        restarted.step(now, Input::Recovered(r.recovered()));
        let quiet = Timers::default().quiet_ms;
        for live in r.m.sessions().filter(|s| !s.state.busy() && s.waiting == 0 && s.notes.iter().all(|n| n.delivered)) {
            let back = restarted.session(&live.id);
            prop_assert!(back.is_some(), "{} was not recovered", live.id);
            let back = back.unwrap_or(live);
            prop_assert_eq!(verdict(live, false, quiet, now).code(), verdict(back, false, quiet, now).code(), "{:?} vs {:?}", live, back);
            let why = |o: &Outcome| match o {
                Outcome::Failed(why) | Outcome::HostDied(why) => Some(why.clone()),
                Outcome::Done | Outcome::None => None,
            };
            prop_assert_eq!(why(&live.outcome), why(&back.outcome), "the reason wait reports");
            prop_assert_eq!((&live.model, &live.effort), (&back.model, &back.effort));
        }
    }
}
