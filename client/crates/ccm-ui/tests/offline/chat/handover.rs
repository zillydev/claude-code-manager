//! Live to settled without drift: a new turn's live prompt and reply hand over to the session file in place (the first
//! row on screen keeps its top and the rows their height, within 0.5 pt on every frame, at the bottom and scrolled
//! up), and a tool card opened while live stays open once its row settles. The CLI plays `turn-reply` held before its
//! result; at the release `ccm-replay --append` writes the turn's session lines, built from the lines the CLI printed,
//! as the real CLI writes them while its turn runs.

use std::cell::Cell;
use std::path::Path;

use ccm_domain::SessionState::Running;
use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::machines::focus::escape::TurnActivity;
use ccm_ui::State;
use rune::Runtime;
use serde_json::{Value, json};

use super::images::{attached, paste};
use super::{HOSTED, enter, sent, show};
use crate::support::{BEFORE_RESULT, Replay, Seed, TestApp, press_labelled, settle, type_text};
use crate::test_app::fixtures::FIXTURES;
use crate::test_app::{append, session_file};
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

/// The height of the context footer the last row draws, which the reply gains under it once its turn ends.
fn footer_h(rt: &Runtime<State>) -> f32 {
    let Some(last) = rt.state.transcript_view().rows().last().map(|r| r.key.clone()) else { return 0.0 };
    let footer = rt.elements().into_iter().find(|e| !e.exiting && e.path.contains(&last) && e.key.as_deref() == Some("context-footer"));
    footer.map_or(0.0, |e| e.rect[3])
}

/// Releases the CLI and checks every frame of the hand-over keeps the first row on screen where it was, the rows at
/// their height and the images drawn as many, until the file holds the turn and 240 frames after. The one change is
/// the context footer the reply gains as its turn ends: the rows grow by its height once and for good, and at the
/// bottom the view follows it up by as much.
fn holds_through_the_hand_over(app: &mut TestApp, case: &str) {
    let (key, top) = first_on_screen(&app.rt);
    let follows = at_bottom(&app.rt);
    let shift = if follows { -1.0 } else { 0.0 };
    let content = |rt: &Runtime<State>| rt.state.transcript_view().scroll.content_h();
    let anchor = |rt: &Runtime<State>| drawn_rows(rt).into_iter().find(|(k, _)| *k == key).map(|(_, r)| r[1]);
    let Some(live_h) = content(&app.rt) else { panic!("{case}: rows laid out") };
    // The footer drawn so far, and whether the rows and the anchor took it in: the scroll reports and follows its height
    // some frames after it draws, and never goes back.
    let (grew, grown_h, moved) = (Cell::new(0.0_f32), Cell::new(false), Cell::new(false));
    // The live reply's row, which the settled reply takes over under its key, and its height.
    let row_h = |rt: &Runtime<State>, key: &str| {
        let tv = rt.state.transcript_view();
        let row = tv.rows().iter().chain(tv.live_rows()).find(|r| r.key == key)?;
        Some(tv.heights.height(row, tv.turns().get(row.turn)))
    };
    let Some(reply) = app.rt.state.transcript_view().live_rows().last().map(|r| r.key.clone()) else { panic!("{case}: a live reply") };
    let Some(live_reply_h) = row_h(&app.rt, &reply) else { panic!("{case}: the live reply measured") };
    let images = images_drawn(&app.rt);
    let frames = Cell::new(0);
    let holds = |rt: &Runtime<State>| {
        frames.set(frames.get() + 1);
        let grown = grew.get().max(footer_h(rt));
        grew.set(grown);
        let at = |v: Option<f32>, to: f32| v.is_some_and(|v| (v - to).abs() <= 0.5);
        let one_way = |v: Option<f32>, from: f32, sign: f32, took: &Cell<bool>| {
            let after = from + sign * grown;
            took.set(took.get() || (grown > 0.0 && at(v, after)));
            at(v, after) || (!took.get() && at(v, from))
        };
        let now = anchor(rt);
        assert!(one_way(now, top, shift, &moved), "{case}, frame {}: {key} moved from {top} to {now:?}, footer {grown}", frames.get());
        let h = content(rt);
        assert!(
            one_way(h, live_h, 1.0, &grown_h),
            "{case}, frame {}: the rows went from {live_h} to {h:?} high, footer {grown}",
            frames.get()
        );
        let n = images_drawn(rt);
        assert_eq!(n, images, "{case}, frame {}: a live prompt and its settled line draw its images once between them", frames.get());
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
    let grown = grew.get();
    assert!(grown > 0.0, "{case}: the settled reply draws its footer");
    let (h, now) = (row_h(&app.rt, &reply), anchor(&app.rt));
    assert!(h.is_some_and(|h| (h - (live_reply_h + grown)).abs() <= 0.5), "{case}: {reply} ends {grown} taller than {live_reply_h}: {h:?}");
    let want = top + shift * grown;
    assert!(now.is_some_and(|y| (y - want).abs() <= 0.5), "{case}: {key} ends at {want}: {now:?}");
    assert!(!follows || at_bottom(&app.rt), "{case}: the view still follows the bottom");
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

/// The images the transcript draws (a placeholder while one decodes).
fn images_drawn(rt: &Runtime<State>) -> usize {
    rt.elements().iter().filter(|e| !e.exiting && e.key.as_deref() == Some("image-0")).count()
}

/// `lines` with their first prompt line holding `image` after its text, as Claude writes a prompt sent with one.
fn with_image(lines: &str, image: &ImageAttachment) -> String {
    let mut done = false;
    let mut out = String::new();
    for line in lines.lines() {
        let mut v: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}"));
        if !done && v["type"] == "user" && v["message"]["content"].is_string() {
            let text = v["message"]["content"].take();
            let source = json!({ "type": "base64", "media_type": image.media_type, "data": image.base64 });
            v["message"]["content"] = json!([{ "type": "text", "text": text }, { "type": "image", "source": source }]);
            done = true;
        }
        out.push_str(&v.to_string());
        out.push('\n');
    }
    assert!(done, "a prompt line to hold the image: {lines}");
    out
}

/// A prompt sent with a pasted image draws the image under its bubble from the send, before the CLI writes the
/// prompt's line; the file taking the prompt over draws it once, in the row the live prompt drew it in, moving nothing.
#[test]
fn a_sent_prompts_image_draws_at_once_and_once_through_the_hand_over() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let lines = dir.path().join("settle.jsonl");
    let mut app = Seed::new().copied().size(ccm_ui::tokens::MIN_WINDOW).replay(HOSTED, settling(&lines)).start();
    show(&mut app, HOSTED);
    paste(&mut app, 4);
    attached(&mut app, 1);
    let image = app.rt.state.chat.attachments[0].image.clone();
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.pump_until("the prompt drawn live", |rt| {
        rt.state.transcript_view().live_rows().first().is_some_and(|r| r.key.starts_with("turn:"))
    });
    let key = app.rt.state.transcript_view().live_rows()[0].key.clone();
    app.pump_until("the sent image under the live prompt", |rt| images_drawn(rt) == 1);
    assert!(is_live(&app.rt), "drawn before the file holds the prompt");

    app.until_host(HOSTED, Running);
    std::fs::write(&lines, with_image(&session_lines(&app, None), &image)).unwrap_or_else(|e| panic!("{}: {e}", lines.display()));
    app.hold("settle");
    app.pump_until("the reply drawn live", |rt| rt.state.transcript_view().live_rows().len() >= 2);
    settle(&mut app.rt);
    assert_eq!(images_drawn(&app.rt), 1, "the image stays under the live prompt as the reply streams");
    holds_through_the_hand_over(&mut app, "a prompt with an image");
    assert!(app.rt.state.transcript_view().rows().iter().any(|r| r.key == key), "the settled prompt keeps the live row's key {key}");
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

/// The context footer row `key` draws, as its rect.
fn footer_of(rt: &Runtime<State>, key: &str) -> Vec<[f32; 4]> {
    let drawn = rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(key) && e.key.as_deref() == Some("context-footer"));
    drawn.map(|e| e.rect).collect()
}

/// A follow-up opens a turn that wrote nothing yet: the ended turn's reply keeps its footer and its height on every
/// frame from the send, through the host's start and the live prompt, until the file holds the new turn and after.
#[test]
fn a_sent_follow_up_leaves_the_last_replys_footer_and_height_alone() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let lines = dir.path().join("settle.jsonl");
    let mut app = Seed::new().copied().replay(HOSTED, settling(&lines)).start();
    show(&mut app, HOSTED);
    let Some(last) = app.rt.state.transcript_view().rows().last().map(|r| r.key.clone()) else { panic!("a last reply") };
    let height = |rt: &Runtime<State>| drawn_rows(rt).into_iter().find(|(k, _)| *k == last).map(|(_, r)| r[3]);
    let Some(h0) = height(&app.rt) else { panic!("{last} drawn") };
    assert_eq!(footer_of(&app.rt, &last).len(), 1, "{last} ended with its footer");
    let frames = Cell::new(0);
    let holds = |rt: &Runtime<State>| {
        frames.set(frames.get() + 1);
        assert_eq!(footer_of(rt, &last).len(), 1, "frame {}: {last} keeps its footer", frames.get());
        let h = height(rt);
        assert!(h.is_some_and(|h| (h - h0).abs() <= 0.5), "frame {}: {last} went from {h0} to {h:?} high", frames.get());
    };
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.pump_until("the host running the turn", |rt| {
        holds(rt);
        rt.state.turn() == TurnActivity::Running
    });
    std::fs::write(&lines, session_lines(&app, None)).unwrap_or_else(|e| panic!("{}: {e}", lines.display()));
    app.hold("settle");
    app.pump_until("the reply drawn live", |rt| {
        holds(rt);
        rt.state.transcript_view().live_rows().len() >= 2
    });
    app.release("settle");
    app.pump_until("the file holding the turn", |rt| {
        holds(rt);
        !is_live(rt)
    });
}

/// `TRACE`'s last call's result line, and its final text's line after it.
const LAST_RESULT: &str = "413c52e6-e23c-4301-8d5d-3808841c06fd";
const FINAL_TEXT: &str = "262f593a-c7e5-401c-8ce0-b5fc287c0ac7";

/// The file holds the reply through its calls while its final text is live, and the host goes idle before the file
/// takes the text: the reply's footer waits below the live text, then draws once, below the final text, once the file
/// holds it.
#[test]
fn a_reply_ended_before_the_file_holds_its_text_draws_one_footer_below_it() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let calls = dir.path().join("calls.jsonl");
    let file = calls.display().to_string();
    let play =
        Replay::new(TRACE).hold("calls", LAST_RESULT).flags(&["--append", &file, "--before", LAST_RESULT]).hold("end", BEFORE_RESULT);
    let mut app = sent(Seed::new().copied(), play, "Go on.", Running);
    let all = session_lines(&app, None);
    let at = all.find(FINAL_TEXT).and_then(|at| all[..at].rfind('\n')).map_or(0, |at| at + 1);
    let (through_calls, text) = all.split_at(at);
    std::fs::write(&calls, through_calls).unwrap_or_else(|e| panic!("{}: {e}", calls.display()));
    app.hold("calls");
    app.release("calls");
    app.hold("end");
    let reply = "turn:8918627d-b836-4c67-9287-02ee4f151edf";
    app.pump_until("the final text continuing the settled reply", |rt| rt.state.transcript_view().extension(reply).is_some());
    app.release("end");
    let frames = Cell::new(0);
    app.pump_until("the turn ended", |rt| {
        frames.set(frames.get() + 1);
        assert!(footer_of(rt, reply).is_empty(), "frame {}: no footer above the live text", frames.get());
        rt.state.turn() == TurnActivity::Idle
    });
    for _ in 0..30 {
        let more = app.rt.frame(FRAME);
        assert!(app.rt.state.transcript_view().extension(reply).is_some(), "the file still lacks the text");
        assert!(footer_of(&app.rt, reply).is_empty(), "no footer while the text is live");
        if !more {
            break;
        }
    }
    append(&session_file(&app.root, app.id(HOSTED)), text);
    app.pump_until("the file holding the text", |rt| {
        rt.state.transcript_view().extension(reply).is_none() && !footer_of(rt, reply).is_empty()
    });
    settle(&mut app.rt);
    let footers = footer_of(&app.rt, reply);
    assert_eq!(footers.len(), 1, "one footer: {footers:?}");
    let blocks = app.rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(reply) && e.path.contains("/blocks/"));
    let bottom = blocks.map(|e| e.rect[1] + e.rect[3]).fold(f32::MIN, f32::max);
    assert!(footers[0][1] >= bottom - 0.5, "below the final text: {:?} under {bottom}", footers[0]);
}
