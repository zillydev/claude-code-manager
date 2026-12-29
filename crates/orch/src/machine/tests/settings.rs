//! The model and effort a session runs on: what its CLI lists, and what OpenCode's own record of a session says.

use ccm_domain::SessionId;
use ccm_domain::backend::chat::{Applied, ChatCommand, PromptId, SendMode};

use super::super::UiChat;
use super::*;
use crate::protocol::code;

fn spawn(r: &mut Rig, provider: Provider, model: Option<&str>, effort: Option<&str>) -> ConnId {
    r.request(Request::Spawn {
        automation: None,
        provider,
        cwd: "/w".into(),
        prompt: "go".into(),
        model: model.map(Into::into),
        effort: effort.map(Into::into),
        parent: None,
    })
}

fn info(models: &[ModelChoice]) -> Fact {
    Fact::Info {
        native: None,
        models: models.to_vec(),
    }
}

fn settings(model: &str, effort: &str) -> Fact {
    Fact::Settings {
        model: Some(model.into()),
        effort: Some(effort.into()),
    }
}

fn send(r: &mut Rig, session: &str, model: Option<&str>, effort: Option<&str>) -> ConnId {
    r.request(Request::Send {
        session: session.into(),
        prompt: "more".into(),
        now: false,
        model: model.map(Into::into),
        effort: effort.map(Into::into),
    })
}

fn refusal(r: &Rig, conn: ConnId) -> String {
    match r.replies(conn).as_slice() {
        [Response::Error { message, .. }] => message.clone(),
        other => panic!("not refused: {other:?}"),
    }
}

/// The model and effort that `ls` shows for the only session.
fn shown(r: &Rig) -> (Option<String>, Option<String>) {
    let row = super::super::listing(r.m.sessions(), 0, Default::default())
        .sessions
        .remove(0);
    (row.model, row.effort)
}

fn some(model: &str, effort: &str) -> (Option<String>, Option<String>) {
    (Some(model.into()), Some(effort.into()))
}

#[test]
fn a_cold_opencode_session_goes_on_with_what_its_terminal_chose_and_any_other_with_what_ccm_was_asked()
 {
    for (provider, now, resumed) in [
        (Provider::OpenCode, some("v/b", "high"), (None, None)),
        (Provider::Codex, some("v/a", "low"), some("v/a", "low")),
    ] {
        let mut r = Rig::new();
        spawn(&mut r, provider, Some("v/a"), Some("low"));
        let s = r.started().unwrap();
        r.fact(&s, info(&[]));
        r.fact(&s, settings("v/b", "high"));
        assert_eq!(shown(&r), now, "{provider:?}");
        r.ended(&s, "done");
        r.fact(&s, exit(true));
        let started = |r: &Rig| match r.effects.iter().rev().find_map(|e| match e {
            Effect::Host(HostCmd::Resume { model, effort, .. }) => {
                Some((model.clone(), effort.clone()))
            }
            _ => None,
        }) {
            Some(asked) => asked,
            None => panic!("not resumed"),
        };
        send(&mut r, &s, None, None);
        assert_eq!(started(&r), resumed, "{provider:?}");
        r.ended(&s, "done");
        r.fact(&s, exit(true));
        send(&mut r, &s, Some("v/c"), None);
        assert_eq!(started(&r).0.as_deref(), Some("v/c"), "{provider:?}");
    }
}

/// What `ls` shows for the only session once the daemon was started again.
fn shown_later(r: &Rig) -> (Option<String>, Option<String>) {
    let mut later = Rig::new();
    later.input(Input::Recovered(r.recovered()));
    shown(&later)
}

#[test]
fn what_an_opencode_session_said_it_runs_on_outlives_the_daemon() {
    let mut r = Rig::new();
    spawn(&mut r, Provider::OpenCode, None, None);
    let s = r.started().unwrap();
    r.fact(&s, info(&[]));
    r.fact(&s, settings("v/a", "default"));
    assert_eq!(shown_later(&r), some("v/a", "default"), "nobody named one");
    r.fact(&s, settings("v/b", "high"));
    r.ended(&s, "done");
    r.fact(&s, exit(true));
    assert_eq!(
        (shown(&r), shown_later(&r)),
        (some("v/b", "high"), some("v/b", "high"))
    );
}

/// Asks the cold session for `model`, as `ccm session send` does or as the app does.
fn ask_cold(r: &mut Rig, session: &str, model: &str, app: bool) {
    if !app {
        send(r, session, Some(model), Some("max"));
        return;
    }
    let picks = Applied {
        model: Some(model.into()),
        effort: Some("max".into()),
        ..Applied::default()
    };
    for (command, picks) in [
        (
            ChatCommand::SetModel {
                model: Some(model.into()),
            },
            None,
        ),
        (
            ChatCommand::SetEffort {
                effort: Some("max".into()),
            },
            None,
        ),
        (
            ChatCommand::Send {
                prompt: PromptId("p".into()),
                text: "more".into(),
                images: Vec::new(),
                mode: SendMode::Queue,
            },
            Some(picks),
        ),
    ] {
        let chat = Box::new(UiChat {
            conn: 9,
            session: SessionId::new(session).unwrap(),
            window: String::new(),
            command,
        });
        r.input(Input::Ui { chat, picks });
    }
}

/// A start says what it was asked for before OpenCode was asked whether it lists that.
#[test]
fn an_opencode_session_that_did_not_start_runs_on_what_it_did_before() {
    for app in [false, true] {
        let mut r = Rig::new();
        spawn(&mut r, Provider::OpenCode, None, None);
        let s = r.started().unwrap();
        r.fact(&s, info(&[]));
        r.fact(&s, settings("v/a", "low"));
        r.ended(&s, "done");
        r.fact(&s, exit(true));
        ask_cold(&mut r, &s, "v/typo", app);
        r.fact(&s, settings("v/typo", "max"));
        let message = "model v/typo is not one this CLI lists: v/a".to_owned();
        r.fact(&s, Fact::Failure { message });
        r.fact(
            &s,
            Fact::Exit {
                closed: false,
                at_start: true,
                why: None,
            },
        );
        let wait = r.wait(&[&s], |_| {});
        let report = r.report(wait).unwrap();
        assert_eq!(
            (report.code, report.sessions[0].failure.as_deref()),
            (
                code::FAILED,
                Some("the CLI did not start: model v/typo is not one this CLI lists: v/a")
            )
        );
        let before = some("v/a", "low");
        assert_eq!((shown(&r), shown_later(&r)), (before.clone(), before));
    }
}

/// Its first host since the daemon started has listed no models yet, and the turn would run on the one before.
#[test]
fn an_opencode_session_that_starts_takes_no_model_that_nobody_can_check() {
    let mut r = Rig::new();
    let s = "ses_a";
    r.input(Input::Known {
        session: s.into(),
        provider: Provider::OpenCode,
        cwd: "/w".into(),
    });
    let sent = |r: &Rig, conn| matches!(r.replies(conn).as_slice(), [Response::Sent { .. }]);
    let first = send(&mut r, s, Some("v/a"), None);
    assert!(sent(&r, first), "its start checks that one itself");
    for (model, effort) in [(Some("v/typo"), None), (None, Some("max"))] {
        let conn = send(&mut r, s, model, effort);
        assert!(refusal(&r, conn).contains("still starting"));
    }
    let plain = send(&mut r, s, None, None);
    assert!(sent(&r, plain));
    r.fact(s, info(&[model("v/b", &["max"])]));
    let listed = send(&mut r, s, Some("v/b"), Some("max"));
    assert!(sent(&r, listed));
}

/// What another CLI was asked for need not be a name it lists (an alias), and nobody asks for anything in a plain send.
#[test]
fn what_a_session_runs_on_refuses_no_other_send() {
    for (provider, effort) in [(Provider::Codex, Some("max")), (Provider::OpenCode, None)] {
        let mut r = Rig::new();
        spawn(&mut r, provider, None, None);
        let s = r.started().unwrap();
        r.fact(&s, info(&[]));
        r.fact(&s, settings("v/gone", "low"));
        r.input(Input::Ui {
            chat: Box::new(UiChat {
                conn: 9,
                session: SessionId::new(&s).unwrap(),
                window: String::new(),
                command: ChatCommand::SetModel {
                    model: Some("v/gone".into()),
                },
            }),
            picks: None,
        });
        r.fact(&s, info(&[model("v/a", &["max"])]));
        r.ended(&s, "done");
        let conn = send(&mut r, &s, None, effort);
        assert!(
            matches!(r.replies(conn).as_slice(), [Response::Sent { .. }]),
            "{provider:?}: {:?}",
            r.replies(conn)
        );
    }
}

#[test]
fn an_effort_alone_is_held_to_the_model_an_opencode_session_runs_on() {
    let mut r = Rig::new();
    spawn(&mut r, Provider::OpenCode, None, None);
    let s = r.started().unwrap();
    r.fact(
        &s,
        info(&[
            model("v/a", &["default", "low"]),
            model("v/b", &["default", "max"]),
        ]),
    );
    r.fact(&s, settings("v/a", "default"));
    r.ended(&s, "done");
    let conn = send(&mut r, &s, None, Some("max"));
    assert_eq!(
        refusal(&r, conn),
        "effort max is not one v/a takes: default, low"
    );
    let conn = send(&mut r, &s, None, Some("low"));
    assert!(matches!(
        r.replies(conn).as_slice(),
        [Response::Sent { .. }]
    ));
    r.ended(&s, "done");
    r.fact(&s, exit(true));
    let conn = send(&mut r, &s, None, Some("max"));
    assert!(
        matches!(r.replies(conn).as_slice(), [Response::Sent { .. }]),
        "a terminal may have put it on the other since"
    );
}

/// Only Agy's ids are said with a level behind them (`gemini-4-carbon-low`); any other CLI is told a model it has not.
#[test]
fn a_listed_model_with_a_level_behind_it_is_a_model_of_agys_alone() {
    for (provider, taken) in [
        (Provider::Agy, true),
        (Provider::Claude, false),
        (Provider::Codex, false),
        (Provider::OpenCode, false),
    ] {
        let mut r = Rig::new();
        let conn = spawn(&mut r, provider, Some("m-low"), None);
        let s = r.started().unwrap();
        r.fact(&s, info(&[model("m", &["low"])]));
        let took = matches!(r.replies(conn).as_slice(), [Response::Spawned { .. }]);
        assert_eq!(took, taken, "{provider:?}");
    }
}

/// OpenCode can list hundreds.
#[test]
fn a_refusal_names_a_dozen_models_the_likeliest_first_and_each_effort_once() {
    let mut r = Rig::new();
    let mut models: Vec<_> = (0..40)
        .map(|n| model(&format!("v/other-{n}"), &["low"]))
        .collect();
    models.push(model("w/Opus-5.6", &["low", "max"]));
    let conn = spawn(&mut r, Provider::OpenCode, Some("anthropic/opus"), None);
    let s = r.started().unwrap();
    r.fact(&s, info(&models));
    let why = refusal(&r, conn);
    assert!(
        why.starts_with(
            "model anthropic/opus is not one this CLI lists: w/Opus-5.6, v/other-0, v/other-1, "
        ),
        "{why}"
    );
    assert!(why.ends_with(", v/other-10 and 29 more"), "{why}");

    let conn = spawn(&mut r, Provider::OpenCode, None, Some("huge"));
    let s = r.started().unwrap();
    r.fact(&s, info(&models));
    assert_eq!(
        refusal(&r, conn),
        "effort huge is not one any model takes: low, max"
    );
}
