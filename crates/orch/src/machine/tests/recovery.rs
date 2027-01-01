//! A restarted daemon reading its journal: a turn or question it cut off reads as the host dying, a finished turn whose
//! background work outlived it keeps its outcome, and a second restart reads the same.

use ccm_domain::backend::chat::{
    Applied, BackgroundTask, BackgroundTaskKind, BackgroundTaskRelation, ChatSnapshot, HostPhase,
};
use ccm_domain::backend::shim::{SHIM_PROTOCOL, ShimHello};
use ccm_domain::session::{Provider, SessionId, SessionState};

use super::super::record::{Entry, Recovered};
use super::super::{Effect, Fact, HostCmd, Input, Outcome};
use super::{Rig, exit, permission, question, send};
use crate::clock::Clock;
use crate::protocol::{Request, SendAction, State, Wake, code};

const TURN_CUT: &str = "the daemon stopped while this turn ran; it was not replayed";
const CARD_CUT: &str =
    "the daemon stopped while this session waited on an answer; its question was not replayed";

fn restart(before: &Rig) -> (Rig, Vec<Effect>) {
    let mut after = Rig::new();
    after.effects = before
        .effects
        .iter()
        .filter(|e| matches!(e, Effect::Journal { .. } | Effect::JournalRekey { .. }))
        .cloned()
        .collect();
    let journaled = after.input(Input::Recovered(before.recovered()));
    (after, journaled)
}

fn interrupted(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|e| {
            matches!(
                e,
                Effect::Journal {
                    entry: Entry::Interrupted,
                    ..
                }
            )
        })
        .count()
}

fn check_restarts(r: &Rig, s: &str, last: State, cut: bool, outcome: &Outcome, wake: Wake) {
    assert_eq!(r.state(s), last);
    let (mut first, journaled) = restart(r);
    assert_eq!(interrupted(&journaled), usize::from(cut), "{last:?}");
    assert!(
        !journaled.iter().any(|e| matches!(e, Effect::Host(_))),
        "nothing is replayed"
    );
    let (mut second, again) = restart(&first);
    assert_eq!(interrupted(&again), 0, "a second restart cuts nothing off");
    for rig in [&mut first, &mut second] {
        let back = rig.m.session(s).unwrap();
        assert_eq!(
            (back.state, &back.outcome),
            (State::Cold, outcome),
            "{last:?}"
        );
        let w = rig.wait(&[s], |_| {});
        assert_eq!(rig.wakes(w), Some((wake.code(), vec![wake])), "{last:?}");
    }
}

fn turn_cut() -> Outcome {
    Outcome::HostDied(TURN_CUT.into())
}

#[test]
fn a_restart_cuts_off_a_running_turn() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    check_restarts(&r, &s, State::Running, true, &turn_cut(), Wake::HostDied);
    r.fact(&s, Fact::Background(2));
    check_restarts(&r, &s, State::Running, true, &turn_cut(), Wake::HostDied);
}

#[test]
fn a_restart_cuts_off_a_question_whether_or_not_its_turn_had_ended() {
    let died = Outcome::HostDied(CARD_CUT.into());
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    r.fact(&s, Fact::Card(permission("p1")));
    check_restarts(&r, &s, State::AwaitingInput, true, &died, Wake::HostDied);

    let mut r = Rig::new();
    let s = r.spawned(Provider::Agy, None);
    r.ended(&s, "done");
    let mut card = question("q");
    card.detached = true;
    r.fact(&s, Fact::Card(card));
    check_restarts(&r, &s, State::AwaitingInput, true, &died, Wake::HostDied);
}

/// What a live host says to a daemon that finds it: parked on `cards`, the answer to `answering` on its way.
fn parked(session: &str, cards: &[&str], answering: Option<&str>) -> ShimHello {
    ShimHello {
        automation: None,
        waiting_since_ms: None,
        protocol: SHIM_PROTOCOL,
        capabilities: vec![],
        launch_id: SessionId::new(session).unwrap(),
        canonical_id: SessionId::new(session).unwrap(),
        provider: Provider::Claude,
        cwd: "/w".into(),
        pid: 10,
        pgid: None,
        phase: HostPhase::Live,
        state: SessionState::AwaitingInput,
        started_ms: 0,
        last_wire_ms: 0,
        parent: None,
        minted: false,
        waiting: 0,
        turn_active: Some(true),
        answering: answering.map(str::to_owned),
        wants: Applied::default(),
        snapshot: ChatSnapshot {
            requests: cards.iter().map(|id| question(id)).collect(),
            ..Default::default()
        },
        buffered: vec![],
        overflowed: false,
    }
}

#[test]
fn a_reload_keeps_an_answer_on_its_way_from_asking_again() {
    for (cards, state, wakes) in [
        (&["q"][..], State::Running, None),
        (
            &["q", "other"],
            State::AwaitingInput,
            Some((code::INPUT, vec![Wake::Question])),
        ),
    ] {
        let mut r = Rig::new();
        let s = r.spawned(Provider::Claude, None);
        let now = r.clock.now();
        r.m.reconcile(&parked(&s, cards, Some("q")), now);
        assert_eq!(r.state(&s), state);
        let w = r.wait(&[&s], |_| {});
        assert_eq!(r.wakes(w), wakes);
        r.fact(
            &s,
            Fact::AnswerFailed {
                request: "q".into(),
            },
        );
        assert_eq!(r.m.session(&s).unwrap().cards.len(), cards.len());
    }
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    let now = r.clock.now();
    r.m.reconcile(&parked(&s, &["q"], None), now);
    assert_eq!(r.state(&s), State::AwaitingInput);
}

#[test]
fn a_restart_keeps_a_finished_turns_outcome_behind_background_work() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    r.fact(&s, Fact::Background(1));
    r.ended(&s, "started the job");
    check_restarts(
        &r,
        &s,
        State::BackgroundWork,
        false,
        &Outcome::Done,
        Wake::Done,
    );

    let mut r = Rig::new();
    let s = r.spawned(Provider::Agy, None);
    r.fact(&s, Fact::Background(1));
    r.fact(
        &s,
        Fact::Failure {
            message: "rate limited".into(),
        },
    );
    r.fact(
        &s,
        Fact::TurnEnded {
            ok: false,
            interrupted: false,
            text: None,
        },
    );
    let failed = Outcome::Failed("rate limited".into());
    check_restarts(&r, &s, State::BackgroundWork, false, &failed, Wake::Failed);
}

#[test]
fn a_restart_keeps_an_idle_sessions_outcome() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    r.ended(&s, "done");
    check_restarts(&r, &s, State::Idle, false, &Outcome::Done, Wake::Done);
}

#[test]
fn an_older_daemons_cut_off_background_work_keeps_its_turns_outcome() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    r.fact(&s, Fact::Background(1));
    r.ended(&s, "started the job");
    r.effects.push(Effect::Journal {
        session: s.clone(),
        entry: Entry::Interrupted,
    });
    let found = r.recovered().pop().unwrap();
    assert_eq!(
        (found.last, found.outcome()),
        (State::BackgroundWork, Outcome::Done)
    );
}

#[test]
fn a_restart_journals_an_interruption_only_for_cut_off_sessions() {
    let found = |last| Recovered {
        automation: None,
        interrupted: false,
        session: format!("{last:?}"),
        aliases: Vec::new(),
        provider: Provider::Claude,
        cwd: "/w".into(),
        model: None,
        effort: None,
        seeded: false,
        parent: None,
        last,
        failure: None,
        died: false,
        at_ms: 0,
    };
    let mut r = Rig::new();
    let all = [
        State::Starting,
        State::Running,
        State::AwaitingInput,
        State::BackgroundWork,
        State::Idle,
        State::Failed,
        State::Cold,
    ];
    let effects = r.input(Input::Recovered(all.into_iter().map(found).collect()));
    let cut: Vec<&str> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Journal {
                session,
                entry: Entry::Interrupted,
            } => Some(session.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(cut, ["Starting", "Running", "AwaitingInput"]);
    let ids: Vec<String> = all.iter().map(|s| format!("{s:?}")).collect();
    let w = r.wait(&ids.iter().map(String::as_str).collect::<Vec<_>>(), |s| {
        s.all = true
    });
    use Wake::{Done, Failed, HostDied};
    assert_eq!(
        r.wakes(w),
        Some((
            code::FAILED,
            vec![HostDied, HostDied, HostDied, Done, Done, Failed, Done]
        ))
    );
}

#[test]
fn a_restart_cuts_off_a_turn_whose_send_was_journaled_before_its_state() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    r.fact(&s, Fact::Background(1));
    r.fact(
        &s,
        Fact::Failure {
            message: "rate limited".into(),
        },
    );
    r.fact(
        &s,
        Fact::TurnEnded {
            ok: false,
            interrupted: false,
            text: None,
        },
    );
    assert_eq!(r.state(&s), State::BackgroundWork);
    r.request(send(&s, "next", false));
    assert_sent_cuts_off(&r, &s, SendAction::Started);

    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    r.ended(&s, "done");
    r.request(Request::Close {
        sessions: vec![s.clone()],
        all: false,
    });
    r.fact(&s, exit(true));
    assert_eq!(r.state(&s), State::Cold);
    r.request(send(&s, "again", false));
    assert_sent_cuts_off(&r, &s, SendAction::Resumed);
}

fn assert_sent_cuts_off(r: &Rig, s: &str, action: SendAction) {
    let sent = r
        .effects
        .iter()
        .rposition(|e| matches!(e, Effect::Journal { entry: Entry::Sent { action: a, .. }, .. } if *a == action))
        .unwrap();
    let mut cut = Rig::new();
    cut.effects = r.effects[..=sent].to_vec();
    let (mut back, journaled) = restart(&cut);
    assert_eq!(interrupted(&journaled), 1, "{action:?}");
    let w = back.wait(&[s], |_| {});
    assert_eq!(
        back.wakes(w),
        Some((code::FAILED, vec![Wake::HostDied])),
        "{action:?}"
    );
    assert_eq!(back.m.session(s).unwrap().outcome, turn_cut(), "{action:?}");
}

#[test]
fn rekeys_follow_a_parent_that_finishes_starting_after_its_child() {
    let mut r = Rig::new();
    let spawn = |parent| Request::Spawn {
        automation: None,
        provider: Provider::Agy,
        cwd: "/w".into(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent,
    };
    r.request(spawn(None));
    let minted = r.started().unwrap();
    r.request(spawn(Some(minted.clone())));
    let child = r.started().unwrap();
    for (from, to) in [(&minted[..], "first"), ("first", "native")] {
        r.input(Input::Rekeyed {
            from: from.into(),
            to: to.into(),
        });
    }
    r.fact(
        "native",
        Fact::Info {
            native: Some(minted.clone()),
            models: vec![],
        },
    );
    let (mut restarted, effects) = restart(&r);
    assert_eq!(
        interrupted(&effects),
        2,
        "only real sessions can be interrupted"
    );
    for rig in [&mut r, &mut restarted] {
        assert_eq!(rig.m.current(&minted), "native");
        assert_eq!(rig.m.current("first"), "native");
        assert_eq!(
            rig.m.session(&child).unwrap().parent.as_deref(),
            Some("native")
        );
        assert_eq!(rig.m.sessions().count(), 2);
    }
}

/// Its shim ran on alone, and nothing it said meanwhile came to a daemon.
#[test]
fn a_reload_finds_what_an_opencode_session_was_switched_to_and_the_work_a_stop_can_end() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::OpenCode, Some("ses_a"));
    r.fact(
        &s,
        Fact::Settings {
            model: Some("v/a".into()),
            effort: None,
        },
    );
    r.ended(&s, "done");
    let mut hello = parked(&s, &[], None);
    let on = Applied {
        model: Some("v/b".into()),
        ..Applied::default()
    };
    hello.provider = Provider::OpenCode;
    (hello.state, hello.turn_active) = (SessionState::Background, Some(false));
    (hello.wants, hello.snapshot.settings) = (on.clone(), on);
    hello.snapshot.activity.background = 2;
    hello.snapshot.activity.background_tasks = [("a", true), ("b", false)]
        .map(|(id, can_stop)| BackgroundTask {
            id: id.into(),
            kind: BackgroundTaskKind::Shell,
            title: id.into(),
            detail: None,
            started_at_ms: None,
            relation: BackgroundTaskRelation::Running,
            can_stop,
            tool_use_id: None,
        })
        .into();
    let now = r.clock.now();
    let mut found = |hello: &ShimHello| {
        let effects = r.m.reconcile(hello, now);
        r.effects.extend(effects);
        r.recovered()[0].model.clone()
    };
    hello.phase = HostPhase::Starting;
    assert_eq!(found(&hello).as_deref(), Some("v/a"), "it may be refused");
    hello.phase = HostPhase::Live;
    assert_eq!(found(&hello).as_deref(), Some("v/b"));
    let stop = r.request(Request::Stop { session: s.clone() });
    assert!(!r.replies(stop).is_empty());
    let ended = r.effects.iter().filter_map(|e| match e {
        Effect::Host(HostCmd::StopTask { task, .. }) => Some(task.as_str()),
        _ => None,
    });
    assert_eq!(ended.collect::<Vec<_>>(), ["a"]);
}
