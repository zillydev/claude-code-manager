//! A fork made here is titled once its first own turn ends, through Rune's real input: Fork from here, a prompt sent
//! from the fork's box to a host `ccm-replay` plays from `claude-wire/turn-reply` (its own turn appended to the fork's
//! file before the turn's end, as the real CLI writes it), then one hostless Claude played from
//! `claude-wire/regenerate-title`, asked with the fork's own turn alone and never shown. With Claude's titling
//! switched off in the CLIs' login environment nothing is asked, and Regenerate title still asks.

use ccm_domain::{SessionId, SessionState};
use ccm_ui::State;
use rune::Runtime;
use serde_json::json;

use crate::chat::enter;
use crate::support::{BEFORE_RESULT, Replay, Seed, TestApp, click, elements, reply, right_click, settle, type_text};
use crate::test_app::fixtures::iso;
use crate::transcript::opened;

/// The session forked: a prompt, then a reply whose fork line is its closing text.
const SESSION: &str = "inbox/discovery";
/// What the recorded title run answers, whatever it is asked.
const RECORDED: &str = "Rune client open snapshot wait";
const OWN_PROMPT: &str = "Rename the sidebar tabs to Inbox and Archive";
const OWN_REPLY: &str = "Renamed them to Inbox and Archive.";

/// The app on a copy of the store with `seed`'s login environment: the fork's host plays a turn that appends `lines`
/// before its result, and a hostless Claude answers a title.
fn app(seed: Seed, lines: &std::path::Path) -> TestApp {
    let file = lines.display().to_string();
    let host = Replay::new("claude-wire/turn-reply").flags(&["--append", &file, "--before", BEFORE_RESULT]);
    opened(seed.copied().replay_any(host).replay_hostless(Replay::new("claude-wire/regenerate-title")), SESSION)
}

/// Fork from here on the reply; frames until the fork is open, and gives its id.
fn fork(app: &mut TestApp) -> SessionId {
    let from = app.sid(SESSION);
    right_click(&mut app.rt, &format!("turn:{}", reply(SESSION, 0)));
    click(&mut app.rt, "turn-fork");
    app.pump_until("the fork", |rt| rt.state.active_id().is_some_and(|s| *s != from) && !rt.state.transcript_view().turns().is_empty());
    settle(&mut app.rt);
    app.rt.state.active_id().cloned().unwrap_or_else(|| panic!("nothing open"))
}

/// The fork's own turn as its CLI writes it, chained on from the fork's last line, to `lines`; then `OWN_PROMPT` sent
/// from the fork's box.
fn own_turn(app: &mut TestApp, fork: &SessionId, lines: &std::path::Path) {
    let row = app.rt.state.data().row(fork).cloned().unwrap_or_else(|| panic!("{fork} is not listed"));
    let stored = std::fs::read_to_string(&row.file_path).unwrap_or_else(|e| panic!("{}: {e}", row.file_path));
    let last = stored.lines().rev().find_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()?["uuid"].as_str().map(str::to_owned));
    let (at, cwd) = (iso(app.now_ms()), row.cwd.unwrap_or_default());
    let base = json!({ "isSidechain": false, "userType": "external", "cwd": cwd, "sessionId": fork.as_str(), "version": "2.1.340", "gitBranch": "main", "timestamp": at });
    let (asked, answered) = ("f0000000-0000-4000-8000-000000000001", "f0000000-0000-4000-8000-000000000002");
    let mut prompt = base.clone();
    prompt["parentUuid"] = last.map_or(serde_json::Value::Null, Into::into);
    prompt["type"] = "user".into();
    prompt["uuid"] = asked.into();
    prompt["message"] = json!({ "role": "user", "content": OWN_PROMPT });
    let mut reply = base;
    reply["parentUuid"] = asked.into();
    reply["type"] = "assistant".into();
    reply["uuid"] = answered.into();
    reply["requestId"] = "req_own".into();
    reply["message"] = json!({
        "id": "msg_own", "type": "message", "role": "assistant", "model": "claude-opus-4-5", "stop_reason": "end_turn",
        "content": [{ "type": "text", "text": OWN_REPLY }], "usage": { "input_tokens": 1, "output_tokens": 1 },
    });
    std::fs::write(lines, format!("{prompt}\n{reply}\n")).unwrap_or_else(|e| panic!("{}: {e}", lines.display()));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, OWN_PROMPT);
    enter(&mut app.rt);
}

fn alias(rt: &Runtime<State>, fork: &SessionId) -> Option<String> {
    rt.state.data().meta.sessions.get(fork.as_str()).and_then(|m| m.alias.clone())
}

/// The title asks every hostless Claude read.
fn asks(app: &TestApp) -> Vec<String> {
    let log = app.config.path().join("cli").join("stdin-hostless.log");
    let read = std::fs::read_to_string(log).unwrap_or_default();
    read.lines().filter(|l| l.contains("generate_session_title")).map(str::to_owned).collect()
}

#[test]
fn a_forks_first_own_turn_names_it_quietly_from_that_turn_alone() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let lines = dir.path().join("own.jsonl");
    let mut app = app(Seed::new(), &lines);
    let fork = fork(&mut app);
    assert!(app.rt.state.data().armed(&fork), "armed by the fork");
    own_turn(&mut app, &fork, &lines);
    app.pump_until("the fork's title", |rt| {
        assert!(!elements(rt).has("session-title-status") && !elements(rt).has("title-status"), "never shown while out");
        alias(rt, &fork).as_deref() == Some(RECORDED)
    });
    let asked = asks(&app);
    assert_eq!(asked.len(), 1, "asked once: {asked:#?}");
    assert!(asked[0].contains(OWN_PROMPT) && asked[0].contains(OWN_REPLY), "with the fork's own turn: {}", asked[0]);
    let parent = crate::support::said(SESSION, &crate::support::prompt(SESSION, 0));
    let opening: String = parent.chars().take(40).collect();
    assert!(!asked[0].contains(&opening), "and not its parent's: {}", asked[0]);
    assert!(asked[0].contains("\"persist\":false"), "{}", asked[0]);
    let data = app.rt.state.data();
    assert!(!data.armed(&fork) && !data.title_out(&fork), "done with it");
    assert_eq!(elements(&app.rt).text("session-name"), Some(RECORDED), "the header names it");
}

#[test]
fn with_claudes_titling_switched_off_a_fork_is_never_asked_and_regenerate_title_still_asks() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let lines = dir.path().join("own.jsonl");
    let mut app = app(Seed::new().login_var("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"), &lines);
    let fork = fork(&mut app);
    own_turn(&mut app, &fork, &lines);
    app.pump_until("the fork's turn ended and its quiet ask answered", |rt| {
        assert!(!elements(rt).has("session-title-status"), "never shown");
        let data = rt.state.data();
        let ended = rt.state.activity(&fork).is_some_and(|a| a.state == SessionState::Idle)
            && data.row(&fork).and_then(|r| r.latest_prompt.as_deref()) == Some(OWN_PROMPT);
        ended && !data.armed(&fork) && !data.title_out(&fork)
    });
    app.settle();
    assert_eq!(asks(&app), Vec::<String>::new(), "no Claude was asked");
    assert_eq!(alias(&app.rt, &fork), None);
    assert!(!elements(&app.rt).has("session-title-status"), "and nothing says so");

    right_click(&mut app.rt, "session-header");
    click(&mut app.rt, "action-regenerate-title");
    app.pump_until("the manual title", |rt| alias(rt, &fork).as_deref() == Some(RECORDED));
    assert_eq!(asks(&app).len(), 1, "a manual ask ignores the opt-out");
}
