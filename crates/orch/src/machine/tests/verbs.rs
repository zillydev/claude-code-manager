//! The verbs and host facts, input by input.

use ccm_domain::backend::chat::AsyncQuestion;
use ccm_domain::backend::request::{Answer, RequestAnswer};
use ccm_domain::session::Provider;

use super::super::record::Entry;
use super::super::{Effect, Fact, HostCmd, Input, Outcome};
use super::{Rig, choose, exit, model, permission, question, send};
use crate::protocol::{AnswerSpec, Request, Response, SendAction, State, Wake, code};

#[test]
fn a_wait_after_the_turn_ended_answers_at_once_and_send_then_wait_never_races() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    let early = r.wait(&[&s], |_| {});
    assert_eq!(r.report(early), None, "the first turn runs");
    r.ended(&s, "all done");
    assert_eq!(r.wakes(early), Some((code::DONE, vec![Wake::Done])));
    let late = r.wait(&[&s], |_| {});
    assert_eq!(
        r.wakes(late),
        Some((code::DONE, vec![Wake::Done])),
        "level-triggered: the end is still there"
    );

    let sent = r.request(send(&s, "more", false));
    assert_eq!(
        r.replies(sent),
        [Response::Sent {
            session: s.clone(),
            action: SendAction::Started
        }]
    );
    assert_eq!(
        r.state(&s),
        State::Running,
        "send marks the turn running before it answers"
    );
    let after = r.wait(&[&s], |_| {});
    assert_eq!(
        r.report(after),
        None,
        "a wait right after a send waits for the new turn"
    );
    r.ended(&s, "second");
    assert_eq!(r.wakes(after), Some((code::DONE, vec![Wake::Done])));
}

#[test]
fn a_rekeyed_session_answers_the_spawn_under_its_native_id_and_forwards_the_old_one() {
    let mut r = Rig::new();
    let conn = r.request(Request::Spawn {
        automation: None,
        provider: Provider::Codex,
        cwd: "/w".into(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: None,
    });
    let minted = r.started().unwrap();
    let parked = r.wait(&[&minted], |_| {});
    r.fact(
        &minted,
        Fact::Info {
            native: Some("codex-1".into()),
            models: Vec::new(),
        },
    );
    assert!(
        matches!(r.replies(conn).as_slice(), [Response::Spawned { session, .. }] if session == "codex-1")
    );
    assert!(r.effects.contains(&Effect::JournalRekey {
        from: minted.clone(),
        to: "codex-1".into()
    }));
    r.ended("codex-1", "hi");
    assert_eq!(
        r.report(parked).unwrap().sessions[0].session,
        "codex-1",
        "a wait on the old id follows the rekey"
    );
    let sent = r.request(send(&minted, "again", false));
    assert!(
        matches!(r.replies(sent).as_slice(), [Response::Sent { session, .. }] if session == "codex-1")
    );
    r.input(Input::Rekeyed {
        from: minted.clone(),
        to: "codex-1".into(),
    });
    assert_eq!(
        r.m.sessions().count(),
        1,
        "the host's own rekey event changes nothing more"
    );
}

#[test]
fn a_spawn_naming_a_model_or_effort_the_cli_does_not_list_is_refused_and_its_host_ended() {
    let mut r = Rig::new();
    let models = vec![model("opus", &["low", "high"]), model("haiku", &[])];
    for (m, e, ok) in [
        (Some("opus"), Some("high"), true),
        (Some("gpt-9"), None, false),
        (Some("opus"), Some("ultra"), false),
        (Some("haiku"), Some("low"), false),
        (None, Some("low"), true),
    ] {
        let conn = r.request(Request::Spawn {
            automation: None,
            provider: Provider::Claude,
            cwd: "/w".into(),
            prompt: "go".into(),
            model: m.map(Into::into),
            effort: e.map(Into::into),
            parent: None,
        });
        let id = r.started().unwrap();
        r.fact(
            &id,
            Fact::Info {
                native: None,
                models: models.clone(),
            },
        );
        let replies = r.replies(conn);
        assert_eq!(
            matches!(replies.as_slice(), [Response::Spawned { .. }]),
            ok,
            "{m:?} {e:?}: {replies:?}"
        );
        assert_eq!(
            r.closes(&id),
            usize::from(!ok),
            "a refused spawn's host is ended"
        );
    }
}

#[test]
fn a_spawn_whose_cli_dies_before_its_handshake_is_refused_with_why() {
    let mut r = Rig::new();
    let conn = r.request(Request::Spawn {
        automation: None,
        provider: Provider::Agy,
        cwd: "/w".into(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: Some("p1".into()),
    });
    let id = r.started().unwrap();
    let want = [
        ("CCM_SESSION_ID".to_owned(), id.clone()),
        ("CCM_PARENT_SESSION_ID".to_owned(), "p1".to_owned()),
    ];
    assert!(
        matches!(r.effects.iter().find(|e| matches!(e, Effect::Host(HostCmd::Start { .. }))), Some(Effect::Host(HostCmd::Start { env, .. })) if env == &want)
    );
    r.fact(
        &id,
        Fact::Exit {
            closed: false,
            at_start: true,
            why: Some("agy: not signed in".into()),
        },
    );
    assert!(
        matches!(r.replies(conn).as_slice(), [Response::Error { message, .. }] if message.contains("not signed in"))
    );
    assert_eq!(r.state(&id), State::Cold);
}

#[test]
fn send_now_names_what_each_provider_does_mid_turn() {
    for (provider, plain, now) in [
        (
            Provider::Claude,
            SendAction::Queued,
            SendAction::Interrupted,
        ),
        (Provider::Codex, SendAction::Queued, SendAction::Steered),
        (Provider::Agy, SendAction::Steered, SendAction::Steered),
        (Provider::OpenCode, SendAction::Queued, SendAction::Steered),
    ] {
        let mut r = Rig::new();
        let s = r.spawned(provider, None);
        let a = r.request(send(&s, "plain", false));
        let b = r.request(send(&s, "urgent", true));
        assert_eq!(
            r.replies(a),
            [Response::Sent {
                session: s.clone(),
                action: plain
            }],
            "{provider:?}"
        );
        assert_eq!(
            r.replies(b),
            [Response::Sent {
                session: s.clone(),
                action: now
            }],
            "{provider:?}"
        );
        assert!(r.effects.contains(&Effect::Host(HostCmd::Send {
            session: s.clone(),
            prompt: "urgent".into(),
            mode: now.mode(),
            model: None,
            effort: None
        })));
    }
}

#[test]
fn an_answer_reaches_the_open_card_and_a_stale_or_unparked_one_is_refused() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    let none = r.request(Request::Answer {
        session: s.clone(),
        request: "r1".into(),
        answer: choose(&["1"]),
    });
    assert!(
        matches!(r.replies(none).as_slice(), [Response::Error { message, .. }] if message.contains("stale"))
    );
    r.fact(&s, Fact::Card(question("r1")));
    let parked = r.wait(&[&s], |_| {});
    let report = r.report(parked).unwrap();
    assert_eq!(
        (
            report.code,
            report.sessions[0].card.as_ref().map(|c| c.options.clone())
        ),
        (
            code::INPUT,
            Some(vec!["1. sqlite".into(), "2. postgres".into()])
        )
    );
    let stale = r.request(Request::Answer {
        session: s.clone(),
        request: "0-r0".into(),
        answer: choose(&["1"]),
    });
    assert!(
        matches!(r.replies(stale).as_slice(), [Response::Error { message, .. }] if message.contains("parked on 0-r1"))
    );
    let ok = r.request(Request::Answer {
        session: s.clone(),
        request: "0-r1".into(),
        answer: choose(&["postgres"]),
    });
    assert_eq!(
        r.replies(ok),
        [Response::Answered {
            session: s.clone(),
            request: "0-r1".into()
        }]
    );
    let want = RequestAnswer::Answers {
        answers: vec![(
            "Which db?".into(),
            Answer {
                chosen: vec!["postgres".into()],
                typed: None,
            },
        )],
    };
    assert!(r.effects.contains(&Effect::Host(HostCmd::Answer {
        session: s.clone(),
        request: "r1".into(),
        answer: want
    })));
    r.fact(
        &s,
        Fact::CardGone {
            request: "r1".into(),
        },
    );
    assert_eq!(r.state(&s), State::Running);

    for (id, spec, option) in [
        ("p1", AnswerSpec::Allow, "allow"),
        (
            "p2",
            AnswerSpec::Deny {
                reason: Some("no".into()),
            },
            "deny",
        ),
        ("p3", choose(&["2"]), "deny"),
    ] {
        r.fact(&s, Fact::Card(permission(id)));
        let conn = r.request(Request::Answer {
            session: s.clone(),
            request: format!("0-{id}"),
            answer: spec,
        });
        assert_eq!(r.replies(conn).len(), 1);
        assert!(r.effects.iter().any(|e| matches!(e, Effect::Host(HostCmd::Answer { request, answer: RequestAnswer::Permit { option: o, .. }, .. }) if request == id && o == option)));
    }
    r.fact(&s, Fact::Card(permission("p4")));
    let bad = r.request(Request::Answer {
        session: s.clone(),
        request: "0-p4".into(),
        answer: AnswerSpec::Text { text: "x".into() },
    });
    assert!(
        matches!(r.replies(bad).as_slice(), [Response::Error { message, .. }] if !message.contains("stale"))
    );
    assert_eq!(
        r.state(&s),
        State::AwaitingInput,
        "a refused answer leaves its card open"
    );
}

#[test]
fn a_wait_right_after_an_answer_waits_for_the_turn_and_not_on_the_answered_card() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    r.fact(&s, Fact::Card(question("q")));
    answer(&mut r, &s, "0-q");
    let w = r.wait(&[&s], |_| {});
    assert_eq!(r.report(w), None, "the CLI has yet to confirm the answer");
    assert_eq!(r.state(&s), State::Running);
    let again = r.request(Request::Answer {
        session: s.clone(),
        request: "0-q".into(),
        answer: choose(&["1"]),
    });
    assert!(
        matches!(r.replies(again).as_slice(), [Response::Error { message, .. }] if message.contains("stale"))
    );
    r.fact(&s, Fact::Card(question("q")));
    r.fact(
        &s,
        Fact::CardGone {
            request: "q".into(),
        },
    );
    assert_eq!(r.report(w), None);
    end_turn(&mut r, &s);
    assert_eq!(r.report(w).map(|w| w.code), Some(code::DONE));
}

#[test]
fn an_answer_the_cli_did_not_take_opens_its_card_again() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    let failed = |id: &str| Fact::AnswerFailed { request: id.into() };
    r.fact(&s, Fact::Card(question("q1")));
    r.fact(&s, Fact::Card(question("q2")));
    answer(&mut r, &s, "0-q1");
    answer(&mut r, &s, "0-q2");
    let w = r.wait(&[&s], |_| {});
    r.fact(&s, failed("q2"));
    let report = r.report(w).unwrap();
    assert_eq!(
        (
            report.code,
            report.sessions[0].card.as_ref().map(|c| c.request.as_str())
        ),
        (code::INPUT, Some("0-q2"))
    );
    answer(&mut r, &s, "0-q2");

    r.fact(
        &s,
        Fact::CardGone {
            request: "q2".into(),
        },
    );
    r.fact(&s, failed("q2"));
    assert_eq!(r.state(&s), State::Running, "a withdrawn card stays gone");
    end_turn(&mut r, &s);
    r.fact(&s, failed("q1"));
    assert_eq!(
        r.state(&s),
        State::Idle,
        "a turn's card does not outlive the turn"
    );
}

fn answer(r: &mut Rig, s: &str, request: &str) {
    let conn = r.request(Request::Answer {
        session: s.into(),
        request: request.into(),
        answer: choose(&["1"]),
    });
    assert!(matches!(
        r.replies(conn).as_slice(),
        [Response::Answered { .. }]
    ));
}

fn end_turn(r: &mut Rig, s: &str) {
    r.fact(
        s,
        Fact::TurnEnded {
            ok: true,
            interrupted: false,
            text: None,
        },
    );
}

#[test]
fn an_async_note_wakes_one_wait_with_2_keeps_running_and_repeats_in_the_final_report() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Codex, None);
    let first = r.wait(&[&s], |_| {});
    r.fact(
        &s,
        Fact::Note {
            text: "Pick a db".into(),
            questions: vec![AsyncQuestion {
                title: "db?".into(),
                options: vec!["pg".into()],
            }],
        },
    );
    assert_eq!(r.wakes(first), Some((code::INPUT, vec![Wake::Note])));
    assert_eq!(r.state(&s), State::Running, "a note parks nothing");
    let second = r.wait(&[&s], |_| {});
    assert_eq!(r.report(second), None, "the note woke once");
    let steer = r.request(send(&s, "use pg", true));
    assert_eq!(
        r.replies(steer),
        [Response::Sent {
            session: s.clone(),
            action: SendAction::Steered
        }]
    );
    r.ended(&s, "done with pg");
    let report = r.report(second).unwrap();
    assert_eq!(
        (report.code, report.sessions[0].notes.len()),
        (code::DONE, 1),
        "the turn's report repeats its note"
    );
}

#[test]
fn close_answers_once_every_host_exited_and_frees_nothing_it_never_held() {
    let mut r = Rig::new();
    let a = r.spawned(Provider::Claude, None);
    let b = r.spawned(Provider::Agy, None);
    let conn = r.request(Request::Close {
        sessions: Vec::new(),
        all: true,
    });
    assert_eq!((r.closes(&a), r.closes(&b)), (1, 1));
    r.fact(&a, exit(true));
    assert!(r.replies(conn).is_empty(), "one host still runs");
    r.fact(&b, exit(true));
    assert!(
        matches!(r.replies(conn).as_slice(), [Response::Closed { sessions }] if sessions.len() == 2)
    );
    assert_eq!((r.state(&a), r.state(&b)), (State::Cold, State::Cold));
    let again = r.request(Request::Close {
        sessions: vec![a.clone()],
        all: false,
    });
    assert!(
        matches!(r.replies(again).as_slice(), [Response::Closed { .. }]),
        "a cold session closes at once"
    );
}

#[test]
fn a_crashed_host_fails_the_wait_and_the_next_send_resumes_it_cold() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    let w = r.wait(&[&s], |_| {});
    r.fact(&s, exit(false));
    assert_eq!(r.wakes(w), Some((code::FAILED, vec![Wake::HostDied])));
    assert_eq!(r.state(&s), State::Failed);
    let sent = r.request(send(&s, "retry", false));
    assert_eq!(
        r.replies(sent),
        [Response::Sent {
            session: s.clone(),
            action: SendAction::Resumed
        }]
    );
    assert!(matches!(
        r.effects.last(),
        Some(Effect::Host(HostCmd::Resume { .. }))
            | Some(Effect::Journal { .. })
            | Some(Effect::Reply { .. })
    ));
    assert_eq!(r.state(&s), State::Starting);
}

#[test]
fn a_host_that_dies_mid_turn_reports_the_turns_failure_with_its_exit() {
    let why = "Requested entity was not found; exit 1";
    for parked in [false, true] {
        let mut r = Rig::new();
        let s = r.spawned(Provider::Agy, None);
        if parked {
            r.fact(&s, Fact::Card(question("q1")));
        }
        let w = (!parked).then(|| r.wait(&[&s], |_| {}));
        r.fact(
            &s,
            Fact::Failure {
                message: "Requested entity was not found".into(),
            },
        );
        r.fact(&s, exit(false));
        assert_eq!(
            r.m.session(&s).unwrap().outcome,
            Outcome::HostDied(why.into()),
            "parked: {parked}"
        );
        if let Some(w) = w {
            let report = r.report(w).unwrap();
            assert_eq!(report.sessions[0].wake, Wake::HostDied);
            assert_eq!(report.sessions[0].failure.as_deref(), Some(why));
        }
    }
}

#[test]
fn a_start_that_failed_with_a_reason_is_reported_as_that_reason_alone() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::OpenCode, None);
    r.fact(&s, exit(true));
    r.request(send(&s, "go on", false));
    let message = "This OpenCode session was archived or deleted".to_owned();
    r.fact(&s, Fact::Failure { message });
    r.fact(
        &s,
        Fact::Exit {
            closed: false,
            at_start: true,
            why: None,
        },
    );
    let w = r.wait(&[&s], |_| {});
    let why = "the CLI did not start: This OpenCode session was archived or deleted";
    assert_eq!(
        r.report(w).unwrap().sessions[0].failure.as_deref(),
        Some(why)
    );
}

#[test]
fn a_host_that_dies_between_turns_never_reports_an_earlier_turns_failure() {
    // A detached Agy request can open (and settle) a card after the turn ended, with no new turn begun.
    for interrupted in [true, false] {
        for (card, gone) in [(false, false), (true, false), (true, true)] {
            let mut r = Rig::new();
            let s = r.spawned(Provider::Agy, None);
            r.fact(
                &s,
                Fact::Failure {
                    message: "stale".into(),
                },
            );
            r.fact(
                &s,
                Fact::TurnEnded {
                    ok: false,
                    interrupted,
                    text: None,
                },
            );
            if card {
                r.fact(&s, Fact::Card(question("q1")));
            }
            if gone {
                r.fact(
                    &s,
                    Fact::CardGone {
                        request: "q1".into(),
                    },
                );
            }
            r.fact(&s, exit(false));
            assert_eq!(
                r.m.session(&s).unwrap().outcome,
                Outcome::HostDied("exit 1".into()),
                "interrupted: {interrupted}, card: {card}, gone: {gone}"
            );
        }
    }
}

#[test]
fn a_turn_failure_fails_the_wait_until_the_next_send() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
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
    let w = r.wait(&[&s], |_| {});
    let report = r.report(w).unwrap();
    assert_eq!(
        (report.code, report.sessions[0].failure.as_deref()),
        (code::FAILED, Some("rate limited"))
    );
    r.request(send(&s, "again", false));
    assert_eq!(
        r.state(&s),
        State::Running,
        "Failed → Running on a warm host"
    );
}

#[test]
fn wait_all_waits_for_every_session_but_breaks_at_once_on_a_question() {
    let mut r = Rig::new();
    let a = r.spawned(Provider::Claude, None);
    let b = r.spawned(Provider::Codex, None);
    let all = r.wait(&[&a, &b], |s| s.all = true);
    r.ended(&a, "a done");
    assert_eq!(r.report(all), None, "b still runs");
    r.ended(&b, "b done");
    assert_eq!(
        r.wakes(all),
        Some((code::DONE, vec![Wake::Done, Wake::Done]))
    );
    r.request(send(&a, "more", false));
    r.request(send(&b, "more", false));
    let all = r.wait(&[&a, &b], |s| s.all = true);
    r.fact(&b, Fact::Card(question("q")));
    assert_eq!(
        r.wakes(all),
        Some((code::INPUT, vec![Wake::Pending, Wake::Question]))
    );
}

#[test]
fn an_unknown_session_is_refused_and_a_known_cold_one_resumes() {
    let mut r = Rig::new();
    let conn = r.request(send("nope", "hi", false));
    assert!(
        matches!(r.replies(conn).as_slice(), [Response::Error { message, .. }] if message.contains("no session nope"))
    );
    let unknown = r.wait(&["nope"], |_| {});
    assert!(
        matches!(
            r.replies(unknown).as_slice(),
            [Response::Error { code: 1, .. }]
        ),
        "a wait on no known session is refused, never done"
    );
    r.input(Input::Known {
        session: "disk-1".into(),
        provider: Provider::Agy,
        cwd: "/w".into(),
    });
    let w = r.wait(&["disk-1"], |_| {});
    assert_eq!(
        r.wakes(w),
        Some((code::DONE, vec![Wake::Done])),
        "a cold session is done"
    );
    let sent = r.request(send("disk-1", "hi", false));
    assert_eq!(
        r.replies(sent),
        [Response::Sent {
            session: "disk-1".into(),
            action: SendAction::Resumed
        }]
    );
    assert_eq!(r.started().as_deref(), Some("disk-1"));
}

#[test]
fn a_prompt_queued_behind_the_turn_holds_the_wait_until_its_own_turn_ends() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    let sent = r.request(send(&s, "b", false));
    assert_eq!(
        r.replies(sent),
        [Response::Sent {
            session: s.clone(),
            action: SendAction::Queued
        }]
    );
    r.fact(&s, Fact::Waiting(1));
    let w = r.wait(&[&s], |_| {});
    r.ended(&s, "reply a");
    assert_eq!(
        r.report(w),
        None,
        "turn a ended, but b waits to run: the wait is about b"
    );
    r.fact(&s, Fact::Running);
    r.fact(&s, Fact::Waiting(0));
    r.ended(&s, "reply b");
    assert_eq!(r.wakes(w), Some((code::DONE, vec![Wake::Done])));

    r.request(send(&s, "c", false));
    r.fact(&s, Fact::Waiting(1));
    let w = r.wait(&[&s], |_| {});
    r.fact(&s, exit(false));
    let report = r.report(w).unwrap();
    assert_eq!(report.sessions[0].wake, Wake::HostDied);
    let why = report.sessions[0].failure.clone().unwrap();
    assert!(
        why.ends_with("; 1 queued prompt(s) never ran: send them again"),
        "{why}"
    );
    assert_eq!(r.m.session(&s).unwrap().waiting, 0);
}

#[test]
fn a_session_found_on_disk_is_journaled_so_a_restart_finds_its_turn_interrupted() {
    let mut r = Rig::new();
    let known = r.input(Input::Known {
        session: "disk-1".into(),
        provider: Provider::Claude,
        cwd: "/w".into(),
    });
    assert_eq!(
        known,
        [Effect::Journal {
            session: "disk-1".into(),
            entry: Entry::Known {
                provider: Provider::Claude,
                cwd: "/w".into()
            }
        }]
    );
    assert!(
        r.input(Input::Known {
            session: "disk-1".into(),
            provider: Provider::Claude,
            cwd: "/w".into()
        })
        .is_empty(),
        "once"
    );
    r.request(send("disk-1", "go", false));
    r.fact("disk-1", Fact::Running);
    let found = r.recovered().pop().unwrap();
    assert_eq!(found.last, State::Running);
    let mut restarted = Rig::new();
    restarted.input(Input::Recovered(vec![found]));
    let w = restarted.wait(&["disk-1"], |_| {});
    assert_eq!(
        restarted.wakes(w),
        Some((code::FAILED, vec![Wake::HostDied]))
    );
}

#[test]
fn every_open_card_is_answerable_and_the_turn_runs_once_none_is_left() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    r.fact(&s, Fact::Card(question("q1")));
    r.fact(&s, Fact::Card(question("q2")));
    r.fact(&s, Fact::Card(question("q2")));
    assert_eq!(
        r.m.session(&s).unwrap().cards.len(),
        2,
        "a card heard twice is one card"
    );
    let w = r.wait(&[&s], |_| {});
    assert_eq!(
        r.report(w).unwrap().sessions[0]
            .card
            .as_ref()
            .map(|c| c.request.clone()),
        Some("0-q1".into()),
        "the head card is reported"
    );
    let stale = r.request(Request::Answer {
        session: s.clone(),
        request: "0-q9".into(),
        answer: choose(&["1"]),
    });
    assert!(
        matches!(r.replies(stale).as_slice(), [Response::Error { message, .. }] if message.contains("parked on 0-q1"))
    );

    let second = r.request(Request::Answer {
        session: s.clone(),
        request: "0-q2".into(),
        answer: choose(&["2"]),
    });
    assert_eq!(
        r.replies(second),
        [Response::Answered {
            session: s.clone(),
            request: "0-q2".into()
        }]
    );
    r.fact(
        &s,
        Fact::CardGone {
            request: "q2".into(),
        },
    );
    assert_eq!(r.state(&s), State::AwaitingInput, "q1 still asks");
    let first = r.request(Request::Answer {
        session: s.clone(),
        request: "0-q1".into(),
        answer: choose(&["1"]),
    });
    assert_eq!(
        r.replies(first),
        [Response::Answered {
            session: s.clone(),
            request: "0-q1".into()
        }]
    );
    r.fact(
        &s,
        Fact::CardGone {
            request: "q1".into(),
        },
    );
    assert_eq!(
        r.state(&s),
        State::Running,
        "the turn runs on once no card is left"
    );
}

#[test]
fn a_host_that_crashes_while_it_is_closed_answers_the_close() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    let conn = r.request(Request::Close {
        sessions: vec![s.clone()],
        all: false,
    });
    assert!(r.replies(conn).is_empty(), "the close waits for the exit");
    r.fact(
        &s,
        Fact::Exit {
            closed: false,
            at_start: false,
            why: Some("killed".into()),
        },
    );
    assert_eq!(
        r.replies(conn),
        [Response::Closed {
            sessions: vec![s.clone()]
        }]
    );
}

#[test]
fn a_close_that_meets_a_spawn_being_refused_is_answered() {
    let spawn = || Request::Spawn {
        automation: None,
        provider: Provider::Claude,
        cwd: "/w".into(),
        prompt: "go".into(),
        model: Some("gpt-9".into()),
        effort: None,
        parent: None,
    };
    let unlisted = |r: &mut Rig, id: &str| {
        r.fact(
            id,
            Fact::Info {
                native: None,
                models: vec![model("opus", &[])],
            },
        )
    };
    let late = |r: &mut Rig, _: &str| r.advance(90_000);
    for refuse in [
        &unlisted as &dyn Fn(&mut Rig, &str) -> Vec<Effect>,
        &late,
    ] {
        let mut r = Rig::new();
        r.request(spawn());
        let id = r.started().unwrap();
        let close = r.request(Request::Close {
            sessions: Vec::new(),
            all: true,
        });
        assert!(r.replies(close).is_empty(), "its host still runs");
        refuse(&mut r, &id);
        assert!(r.replies(close).is_empty(), "refused, and still exiting");
        r.fact(&id, exit(true));
        assert_eq!(
            r.replies(close),
            [Response::Closed { sessions: vec![id] }]
        );
    }
}

#[test]
fn a_refused_spawn_leaves_no_row_and_no_session_to_wait_on() {
    let mut r = Rig::new();
    for refuse in [
        Fact::Info {
            native: None,
            models: vec![model("opus", &[])],
        },
        Fact::Exit {
            closed: false,
            at_start: true,
            why: Some("no binary".into()),
        },
    ] {
        let conn = r.request(Request::Spawn {
            automation: None,
            provider: Provider::Claude,
            cwd: "/w".into(),
            prompt: "go".into(),
            model: Some("gpt-9".into()),
            effort: None,
            parent: None,
        });
        let id = r.started().unwrap();
        r.fact(&id, refuse);
        assert!(matches!(
            r.replies(conn).as_slice(),
            [Response::Error { .. }]
        ));
        assert!(r.effects.contains(&Effect::Journal {
            session: id.clone(),
            entry: Entry::Refused {
                why: match r.replies(conn).as_slice() {
                    [Response::Error { message, .. }] => message.clone(),
                    _ => unreachable!(),
                }
            }
        }));
        assert!(
            !super::super::listing(r.m.sessions(), 0, Default::default())
                .sessions
                .iter()
                .any(|row| row.session == id),
            "no ghost row in ls"
        );
        let w = r.wait(&[&id], |_| {});
        assert!(
            matches!(r.replies(w).as_slice(), [Response::Error { message, .. }] if message.contains("no session"))
        );
    }
    let conn = r.request(Request::Spawn {
        automation: None,
        provider: Provider::Agy,
        cwd: "/w".into(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: None,
    });
    let late = r.started().unwrap();
    r.advance(90_000);
    assert!(matches!(
        r.replies(conn).as_slice(),
        [Response::Error { .. }]
    ));
    assert!(
        r.m.session(&late).is_none(),
        "a handshake that never came leaves no session either"
    );
}

#[test]
fn a_cards_request_id_from_an_earlier_host_is_stale_though_the_cli_reuses_it() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Codex, None);
    r.fact(&s, Fact::Card(question("1")));
    let first = r.wait(&[&s], |_| {});
    let old = r.report(first).unwrap().sessions[0]
        .card
        .clone()
        .unwrap()
        .request;
    let closed = r.request(Request::Close {
        sessions: vec![s.clone()],
        all: false,
    });
    r.fact(&s, exit(true));
    assert!(matches!(
        r.replies(closed).as_slice(),
        [Response::Closed { .. }]
    ));
    r.advance(5_000);
    r.request(send(&s, "again", false));
    r.fact(
        &s,
        Fact::Info {
            native: None,
            models: Vec::new(),
        },
    );
    r.fact(&s, Fact::Card(question("1")));
    let second = r.wait(&[&s], |_| {});
    let new = r.report(second).unwrap().sessions[0]
        .card
        .clone()
        .unwrap()
        .request;
    assert_ne!(old, new, "the new host's \"1\" is another request");
    let stale = r.request(Request::Answer {
        session: s.clone(),
        request: old,
        answer: choose(&["1"]),
    });
    assert!(
        matches!(r.replies(stale).as_slice(), [Response::Error { message, .. }] if message.contains("stale"))
    );
    let ok = r.request(Request::Answer {
        session: s.clone(),
        request: new.clone(),
        answer: choose(&["1"]),
    });
    assert_eq!(
        r.replies(ok),
        [Response::Answered {
            session: s.clone(),
            request: new
        }]
    );
    assert!(
        matches!(r.effects.last(), Some(Effect::Reply { .. }))
            && r.effects.iter().any(
                |e| matches!(e, Effect::Host(HostCmd::Answer { request, .. }) if request == "1")
            ),
        "the CLI hears its own id"
    );
}

#[test]
fn a_watch_naming_no_known_session_is_refused_and_one_of_none_follows_all() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    let refused = r.request(Request::Watch {
        sessions: vec![s.clone(), "nope".into()],
        tools_only: false,
    });
    assert!(
        matches!(r.replies(refused).as_slice(), [Response::Error { message, code: 1 }] if message.contains("no session nope"))
    );
    let all = r.request(Request::Watch {
        sessions: Vec::new(),
        tools_only: false,
    });
    assert_eq!(
        r.replies(all),
        [Response::Watching {
            sessions: Vec::new()
        }]
    );
}

#[test]
fn a_send_naming_a_model_or_effort_the_cli_does_not_list_is_refused() {
    let mut r = Rig::new();
    let conn = r.request(Request::Spawn {
        automation: None,
        provider: Provider::Codex,
        cwd: "/w".into(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: None,
    });
    let s = r.started().unwrap();
    r.fact(
        &s,
        Fact::Info {
            native: None,
            models: vec![model("gpt-6", &["low", "high"])],
        },
    );
    assert!(matches!(
        r.replies(conn).as_slice(),
        [Response::Spawned { .. }]
    ));
    r.ended(&s, "ok");
    let sends = r
        .effects
        .iter()
        .filter(|e| matches!(e, Effect::Host(HostCmd::Send { .. })))
        .count();
    for (m, e) in [
        (Some("gpt-9"), None),
        (None, Some("ultra")),
        (Some("gpt-6"), Some("max")),
    ] {
        let conn = r.request(Request::Send {
            session: s.clone(),
            prompt: "p".into(),
            now: false,
            model: m.map(Into::into),
            effort: e.map(Into::into),
        });
        assert!(
            matches!(
                r.replies(conn).as_slice(),
                [Response::Error { code: 1, .. }]
            ),
            "{m:?} {e:?}"
        );
    }
    assert_eq!(r.state(&s), State::Idle, "a refused send starts nothing");
    assert_eq!(
        r.effects
            .iter()
            .filter(|e| matches!(e, Effect::Host(HostCmd::Send { .. })))
            .count(),
        sends
    );
    let ok = r.request(Request::Send {
        session: s.clone(),
        prompt: "p".into(),
        now: false,
        model: Some("gpt-6".into()),
        effort: Some("high".into()),
    });
    assert!(matches!(r.replies(ok).as_slice(), [Response::Sent { .. }]));

    r.input(Input::Known {
        session: "disk-1".into(),
        provider: Provider::Claude,
        cwd: "/w".into(),
    });
    let cold = r.request(Request::Send {
        session: "disk-1".into(),
        prompt: "p".into(),
        now: false,
        model: Some("anything".into()),
        effort: None,
    });
    assert!(
        matches!(r.replies(cold).as_slice(), [Response::Sent { .. }]),
        "no catalog yet: nothing to hold it to"
    );
}

#[test]
fn a_card_of_several_questions_labels_each_line_with_its_question() {
    use ccm_domain::backend::request::{
        Question, QuestionOption, RequestBody, RequestCard, RequestSource,
    };
    let option = |v: &str| QuestionOption {
        value: v.into(),
        label: v.into(),
        description: None,
        preview: None,
    };
    let q = |text: &str, options: &[&str]| Question {
        key: text.into(),
        header: None,
        text: text.into(),
        options: options.iter().map(|o| option(o)).collect(),
        multi_select: false,
        other: None,
        secret: false,
    };
    let two = RequestCard::new(
        "c",
        RequestSource::ClaudeQuestion,
        RequestBody::Questions {
            questions: vec![
                q("Which db?", &["sqlite", "pg"]),
                q("Which port?", &["5432"]),
            ],
        },
        None,
    );
    let view = super::super::card_view(&two, "0-c");
    assert_eq!(view.text, "q1: Which db?\nq2: Which port?");
    assert_eq!(view.options, ["q1: 1. sqlite", "q1: 2. pg", "q2: 1. 5432"]);
    let one = super::super::card_view(&question("d"), "0-d");
    assert_eq!(
        (one.text.as_str(), one.options[0].as_str()),
        ("Which db?", "1. sqlite"),
        "one question needs no label"
    );
}

#[test]
fn a_stop_says_whether_a_turn_was_running() {
    let mut r = Rig::new();
    let s = r.spawned(Provider::Claude, None);
    let busy = r.request(Request::Stop { session: s.clone() });
    assert!(matches!(
        r.replies(busy).as_slice(),
        [Response::Stopped {
            interrupted: true,
            ..
        }]
    ));
    r.ended(&s, "done");
    let idle = r.request(Request::Stop { session: s.clone() });
    assert!(matches!(
        r.replies(idle).as_slice(),
        [Response::Stopped {
            interrupted: false,
            ..
        }]
    ));
}
