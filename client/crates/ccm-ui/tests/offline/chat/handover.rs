//! Live to settled without drift: a new turn's live prompt and reply hand over to the session file in place (the first
//! row on screen keeps its top and the rows their height, within 0.5 pt on every frame, at the bottom and scrolled
//! up), and a tool card opened while live stays open once its row settles. The CLI plays `turn-reply` held before its
//! result; at the release `ccm-replay --append` writes the turn's session lines, built from the lines the CLI printed,
//! as the real CLI writes them while its turn runs.

use std::cell::Cell;
use std::path::Path;

use ccm_domain::SessionState::Running;
use ccm_ui::State;
use rune::Runtime;
use serde_json::{Value, json};

use super::{HOSTED, sent};
use crate::support::{BEFORE_RESULT, Replay, Seed, TestApp, press_labelled, settle};
use crate::test_app::fixtures::FIXTURES;
use crate::test_app::session_file;
use crate::transcript::{FRAME, at_bottom, drawn_rows, viewport, wheel};

const TRACE: &str = "claude-wire/turn-reply";

/// `TRACE` held before its result, its session lines appended there from `lines` (written once the app has laid the
/// session out, before the release).
fn settling(lines: &Path) -> Replay {
    let file = lines.display().to_string();
    Replay::new(TRACE).hold("settle", BEFORE_RESULT).flags(&["--append", &file, "--before", BEFORE_RESULT])
}

/// The session lines the CLI writes for `TRACE`'s turn: each user and assistant line it printed (through the line
/// `through` names, when one does), chained on from the session's last line, in its folder.
fn session_lines(app: &TestApp, through: Option<&str>) -> String {
    let file = session_file(&app.root, app.id(HOSTED));
    let stored = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let last = stored.lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok()?["uuid"].as_str().map(str::to_owned));
    let cwd = app.listed(HOSTED).cwd.unwrap_or_default();
    let trace = Path::new(FIXTURES).join(format!("{TRACE}.jsonl"));
    let text = std::fs::read_to_string(&trace).unwrap_or_else(|e| panic!("{}: {e}", trace.display()));
    let printed = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok()?["stdout"].as_str().and_then(|s| serde_json::from_str::<Value>(s).ok()))
        .filter(|v| v["type"] == "user" || v["type"] == "assistant");
    let mut parent = last.map_or(Value::Null, Value::String);
    let mut out = String::new();
    for v in printed {
        let line = json!({
            "parentUuid": parent,
            "isSidechain": false,
            "userType": "external",
            "cwd": cwd,
            "sessionId": v["session_id"],
            "version": "2.1.332",
            "gitBranch": "main",
            "type": v["type"],
            "message": v["message"],
            "requestId": v["request_id"],
            "toolUseResult": v["tool_use_result"],
            "uuid": v["uuid"],
            "timestamp": v["timestamp"],
        });
        parent = v["uuid"].clone();
        out.push_str(&line.to_string());
        out.push('\n');
        if through.is_some_and(|u| v["uuid"] == u) {
            break;
        }
    }
    out
}

/// `HOSTED` on a copy of the store at the smallest window, a prompt sent and its whole reply drawn live, the CLI held before its result with
/// the session lines it will append ready.
fn live_turn() -> (TestApp, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let lines = dir.path().join("settle.jsonl");
    // Its own copy of the store: the append writes to the session's file.
    let mut app = sent(Seed::new().copied().size(ccm_ui::tokens::MIN_WINDOW), settling(&lines), "Go on.", Running);
    std::fs::write(&lines, session_lines(&app, None)).unwrap_or_else(|e| panic!("{}: {e}", lines.display()));
    app.hold("settle");
    app.pump_until("the reply drawn live", |rt| rt.state.transcript_view().live_rows().len() >= 2);
    settle(&mut app.rt);
    (app, dir)
}

fn is_live(rt: &Runtime<State>) -> bool {
    let tv = rt.state.transcript_view();
    !tv.live_rows().is_empty() || tv.rows().last().is_some_and(|r| tv.extension(&r.key).is_some())
}

/// The first row drawn in the viewport and its top.
fn first_on_screen(rt: &Runtime<State>) -> (String, f32) {
    let top = viewport(rt)[1];
    let Some((key, rect)) = drawn_rows(rt).into_iter().find(|(_, r)| r[1] + r[3] > top + 0.5) else { panic!("no row on screen") };
    (key, rect[1])
}

/// Releases the CLI and checks every frame of the hand-over keeps the first row on screen where it was and the rows
/// at their height, until the file holds the turn and 240 frames after.
fn holds_through_the_hand_over(app: &mut TestApp, case: &str) {
    let (key, top) = first_on_screen(&app.rt);
    let content = |rt: &Runtime<State>| rt.state.transcript_view().scroll.content_h();
    let Some(live_h) = content(&app.rt) else { panic!("{case}: rows laid out") };
    let frames = Cell::new(0);
    let holds = |rt: &Runtime<State>| {
        frames.set(frames.get() + 1);
        let now = drawn_rows(rt).into_iter().find(|(k, _)| *k == key).map(|(_, r)| r[1]);
        assert!(now.is_some_and(|y| (y - top).abs() <= 0.5), "{case}, frame {}: {key} moved from {top} to {now:?}", frames.get());
        let h = content(rt);
        assert!(h.is_some_and(|h| (h - live_h).abs() <= 0.5), "{case}, frame {}: the rows went from {live_h} to {h:?} high", frames.get());
    };
    app.release("settle");
    app.pump_until(&format!("{case}: the file holding the turn"), |rt| {
        holds(rt);
        !is_live(rt)
    });
    for _ in 0..240 {
        if !app.rt.frame(FRAME) {
            break;
        }
        holds(&app.rt);
    }
}

#[test]
fn a_new_turns_live_prompt_and_reply_hand_over_in_place_at_the_bottom_and_scrolled_up() {
    for scrolled_up in [false, true] {
        let case = if scrolled_up { "scrolled up" } else { "at the bottom" };
        let (mut app, _lines) = live_turn();
        if scrolled_up {
            wheel(&mut app.rt, 160.0);
            assert!(!at_bottom(&app.rt), "{case}: the reader left the bottom");
        } else {
            assert!(at_bottom(&app.rt), "{case}: the view follows the reply");
        }
        holds_through_the_hand_over(&mut app, case);
    }
}

fn has_label(rt: &Runtime<State>, label: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.label.as_deref() == Some(label))
}

fn text_of(rt: &Runtime<State>, key: &str) -> Option<String> {
    rt.elements().into_iter().find(|e| !e.exiting && e.visible[3] > 0.0 && e.key.as_deref() == Some(key)).and_then(|e| e.text)
}

#[test]
fn a_live_bash_call_opened_by_a_press_stays_open_once_it_settles() {
    let (mut app, _lines) = live_turn();
    press_labelled(&mut app.rt, "Show the Bash call");
    assert!(text_of(&app.rt, "script").is_some_and(|s| s.contains("wc -l")), "the live card opens at once");
    app.release("settle");
    app.pump_until("the file holding the turn", |rt| !is_live(rt));
    settle(&mut app.rt);
    assert!(has_label(&app.rt, "Hide the Bash call"), "the settled card is the one the reader opened");
    assert!(text_of(&app.rt, "script").is_some_and(|s| s.contains("wc -l")));
    press_labelled(&mut app.rt, "Hide the Bash call");
    assert!(text_of(&app.rt, "script").is_none(), "and it still closes");
}

/// `TRACE`'s first call's line (a Read) and its result's line.
const CALL_LINE: &str = "91e0dbc5-4941-478c-9f3e-c84421f3bc8a";
const RESULT_LINE: &str = "33a99a19-4ff9-493f-a984-c5a39a60b65d";

fn says_no_result(rt: &Runtime<State>) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.text.as_deref().is_some_and(|t| t == "output · no result" || t.contains("(no result)")))
}

/// The file holds a call while the CLI runs it: the settled card leaves the result's place empty, as the live
/// one did, and says it has none only once the turn ended without one.
#[test]
fn a_settled_call_the_cli_still_runs_shows_no_missing_result() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let lines = dir.path().join("call.jsonl");
    let file = lines.display().to_string();
    // Held before the call line too, whose append reads the lines written once the session is laid out.
    let play = Replay::new(TRACE).hold("call", CALL_LINE).flags(&["--append", &file, "--before", CALL_LINE]).hold("result", RESULT_LINE);
    let mut app = sent(Seed::new().copied().size(ccm_ui::tokens::MIN_WINDOW), play, "Go on.", Running);
    std::fs::write(&lines, session_lines(&app, Some(CALL_LINE))).unwrap_or_else(|e| panic!("{}: {e}", lines.display()));
    app.hold("call");
    app.release("call");
    app.hold("result");
    app.pump_until("the file holding the call", |rt| !is_live(rt) && has_label(rt, "Show the Read call"));
    press_labelled(&mut app.rt, "Show the Read call");
    settle(&mut app.rt);
    assert!(has_label(&app.rt, "Hide the Read call"), "the settled card is open");
    assert!(!says_no_result(&app.rt), "a call still running has a result to come");
    app.release("result");
    app.until_host(HOSTED, ccm_domain::SessionState::Idle);
    app.pump_until("the card says it has no result", says_no_result);
}
