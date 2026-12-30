//! A live turn hands over to the session file in place, including its images and any tool card the reader opened.
//! The replay pauses before the append so the test can check the live rows against their settled counterparts.

use std::cell::Cell;
use std::path::Path;

use ccm_domain::SessionState::Running;
use ccm_domain::backend::transcript::TurnKind;
use ccm_domain::machines::focus::escape::TurnActivity;
use ccm_ui::WindowShell;
use rune::Runtime;
use serde_json::{Value, json};

use super::images::{attached, paste};
use super::{HOSTED, enter, sent, show};
use crate::support::{BEFORE_RESULT, Replay, Seed, TestApp, click, elements, press_labelled, settle, settle_with, type_text};
use crate::test_app::fixtures::{FIXTURES, Ids};
use crate::test_app::{append, session_file};
use crate::transcript::{FRAME, at_bottom, drawn_rows, viewport, wheel};

const TRACE: &str = "claude-wire/turn-reply";

fn settling(lines: &Path) -> Replay {
    let file = lines.display().to_string();
    Replay::new(TRACE).hold("settle", BEFORE_RESULT).flags(&["--append", &file, "--before", BEFORE_RESULT])
}

fn hold_before_result(app: &mut TestApp, lines: &Path) {
    app.hold("settle");
    std::fs::write(lines, session_lines(app, None)).unwrap_or_else(|e| panic!("{}: {e}", lines.display()));
}

fn session_lines(app: &TestApp, through: Option<&str>) -> String {
    let file = session_file(&app.root, app.id(HOSTED));
    let stored = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let last = stored.lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok()?["uuid"].as_str().map(str::to_owned));
    trace_lines(last, &app.wire(HOSTED), &app.listed(HOSTED).cwd.unwrap_or_default(), through)
}

/// `TRACE`'s session lines chained under line `parent`, holding the prompt the CLI read on `wire`, through `through`.
fn trace_lines(parent: Option<String>, wire: &str, cwd: &str, through: Option<&str>) -> String {
    let trace = Path::new(FIXTURES).join(format!("{TRACE}.jsonl"));
    let text = std::fs::read_to_string(&trace).unwrap_or_else(|e| panic!("{}: {e}", trace.display()));
    let printed = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok()?["stdout"].as_str().and_then(|s| serde_json::from_str::<Value>(s).ok()))
        .filter(|v| v["type"] == "user" || v["type"] == "assistant");
    // Replay binds the prompt UUID but keeps the recording's text. The file needs the sent message, including images.
    let prompt = wire.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(|v| v["type"] == "user");
    let Some(prompt) = prompt else { panic!("the CLI must have received the prompt before writing its session line") };
    let mut parent = parent.map_or(Value::Null, Value::String);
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
            "message": if v["isReplay"] == true { &prompt["message"] } else { &v["message"] },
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
    hold_before_result(&mut app, &lines);
    app.pump_until("the reply drawn live", |rt| rt.state.session().transcript_view().live_rows().len() >= 2);
    settle(&mut app.rt);
    (app, dir)
}

fn is_live(rt: &Runtime<WindowShell>) -> bool {
    let tv = rt.state.session().transcript_view();
    !tv.live_rows().is_empty() || tv.rows().last().is_some_and(|r| tv.extension(&r.key).is_some())
}

/// The first row drawn in the viewport and its top.
fn first_on_screen(rt: &Runtime<WindowShell>) -> (String, f32) {
    let top = viewport(rt)[1];
    let Some((key, rect)) = drawn_rows(rt).into_iter().find(|(_, r)| r[1] + r[3] > top + 0.5) else { panic!("no row on screen") };
    (key, rect[1])
}

/// The reply may gain its footer once. Only a view following the bottom moves with it.
fn holds_through_the_hand_over(app: &mut TestApp, case: &str) {
    let (key, top) = first_on_screen(&app.rt);
    let follows = at_bottom(&app.rt);
    let shift = if follows { -1.0 } else { 0.0 };
    let content = |rt: &Runtime<WindowShell>| rt.state.session().transcript_view().scroll.content_h();
    let anchor = |rt: &Runtime<WindowShell>| drawn_rows(rt).into_iter().find(|(k, _)| *k == key).map(|(_, r)| r[1]);
    let Some(live_h) = content(&app.rt) else { panic!("{case}: rows laid out") };
    // The footer drawn so far, and whether the rows and the anchor took it in: the scroll reports and follows its height
    // some frames after it draws, and never goes back.
    let (grew, grown_h, moved) = (Cell::new(0.0_f32), Cell::new(false), Cell::new(false));
    let reply_grew = Cell::new(false);
    let tv = app.rt.state.session().transcript_view();
    let [prompt, reply] = tv.live_rows() else { panic!("{case}: a live prompt and reply") };
    let (prompt, reply) = (prompt.key.clone(), reply.key.clone());
    let Some(live_prompt_h) = measured_h(&app.rt, &prompt) else { panic!("{case}: the live prompt measured") };
    let Some(live_reply_h) = measured_h(&app.rt, &reply) else { panic!("{case}: the live reply measured") };
    let images = images_drawn(&app.rt);
    let frames = Cell::new(0);
    let holds = |rt: &Runtime<WindowShell>| {
        frames.set(frames.get() + 1);
        let footer = footer_of(rt, &reply);
        let grown = grew.get().max(footer.first().map_or(0.0, |r| r[3]));
        grew.set(grown);
        let at = |v: Option<f32>, to: f32| v.is_some_and(|v| (v - to).abs() <= 0.5);
        let one_way = |v: Option<f32>, from: f32, sign: f32, took: &Cell<bool>| {
            let after = from + sign * grown;
            took.set(took.get() || (grown > 0.0 && at(v, after)));
            at(v, after) || (!took.get() && at(v, from))
        };
        let now = anchor(rt);
        assert!(one_way(now, top, shift, &moved), "{case}, frame {}: {key} moved from {top} to {now:?}, footer {grown}", frames.get());
        let h = measured_h(rt, &prompt);
        assert!(at(h, live_prompt_h), "{case}, frame {}: {prompt} went from {live_prompt_h} to {h:?} high", frames.get());
        let h = measured_h(rt, &reply);
        assert!(
            one_way(h, live_reply_h, 1.0, &reply_grew),
            "{case}, frame {}: {reply} went from {live_reply_h} to {h:?} high, footer {grown}",
            frames.get()
        );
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
    app.pump_until(&format!("{case}: the file holding the ended turn"), |rt| {
        holds(rt);
        !is_live(rt) && rt.state.session().turn() == TurnActivity::Idle
    });
    settle_with(|dt| {
        let more = app.rt.frame(dt);
        holds(&app.rt);
        more
    });
    let grown = grew.get();
    assert!(grown > 0.0, "{case}: the settled reply draws its footer");
    let (h, now) = (measured_h(&app.rt, &reply), anchor(&app.rt));
    assert!(h.is_some_and(|h| (h - (live_reply_h + grown)).abs() <= 0.5), "{case}: {reply} ends {grown} taller than {live_reply_h}: {h:?}");
    let total = content(&app.rt);
    assert!(total.is_some_and(|h| (h - (live_h + grown)).abs() <= 0.5), "{case}: content ends {grown} taller than {live_h}: {total:?}");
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

fn has_label(rt: &Runtime<WindowShell>, label: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.label.as_deref() == Some(label))
}

fn text_of(rt: &Runtime<WindowShell>, key: &str) -> Option<String> {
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
fn images_drawn(rt: &Runtime<WindowShell>) -> usize {
    rt.elements().iter().filter(|e| !e.exiting && e.key.as_deref() == Some("image-0")).count()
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
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.pump_until("the prompt drawn live", |rt| {
        rt.state.session().transcript_view().live_rows().first().is_some_and(|r| r.key.starts_with("turn:"))
    });
    let key = app.rt.state.session().transcript_view().live_rows()[0].key.clone();
    app.pump_until("the sent image under the live prompt", |rt| images_drawn(rt) == 1);
    assert!(is_live(&app.rt), "drawn before the file holds the prompt");

    app.until_host(HOSTED, Running);
    hold_before_result(&mut app, &lines);
    app.pump_until("the reply drawn live", |rt| rt.state.session().transcript_view().live_rows().len() >= 2);
    settle(&mut app.rt);
    assert_eq!(images_drawn(&app.rt), 1, "the image stays under the live prompt as the reply streams");
    holds_through_the_hand_over(&mut app, "a prompt with an image");
    assert!(
        app.rt.state.session().transcript_view().rows().iter().any(|r| r.key == key),
        "the settled prompt keeps the live row's key {key}"
    );
}

/// `TRACE`'s first call's line (a Read) and its result's line.
const CALL_LINE: &str = "91e0dbc5-4941-478c-9f3e-c84421f3bc8a";
const RESULT_LINE: &str = "33a99a19-4ff9-493f-a984-c5a39a60b65d";

fn says_no_result(rt: &Runtime<WindowShell>) -> bool {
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
    app.hold("call");
    std::fs::write(&lines, session_lines(&app, Some(CALL_LINE))).unwrap_or_else(|e| panic!("{}: {e}", lines.display()));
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
fn footer_of(rt: &Runtime<WindowShell>, key: &str) -> Vec<[f32; 4]> {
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
    let Some(last) = app.rt.state.session().transcript_view().rows().last().map(|r| r.key.clone()) else { panic!("a last reply") };
    let height = |rt: &Runtime<WindowShell>| drawn_rows(rt).into_iter().find(|(k, _)| *k == last).map(|(_, r)| r[3]);
    let Some(h0) = height(&app.rt) else { panic!("{last} drawn") };
    assert_eq!(footer_of(&app.rt, &last).len(), 1, "{last} ended with its footer");
    let frames = Cell::new(0);
    let holds = |rt: &Runtime<WindowShell>| {
        frames.set(frames.get() + 1);
        assert_eq!(footer_of(rt, &last).len(), 1, "frame {}: {last} keeps its footer", frames.get());
        let h = height(rt);
        assert!(h.is_some_and(|h| (h - h0).abs() <= 0.5), "frame {}: {last} went from {h0} to {h:?} high", frames.get());
    };
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.pump_until("the host running the turn", |rt| {
        holds(rt);
        rt.state.session().turn() == TurnActivity::Running
    });
    hold_before_result(&mut app, &lines);
    app.pump_until("the reply drawn live", |rt| {
        holds(rt);
        rt.state.session().transcript_view().live_rows().len() >= 2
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
    app.hold("calls");
    let all = session_lines(&app, None);
    let at = all.find(FINAL_TEXT).and_then(|at| all[..at].rfind('\n')).map_or(0, |at| at + 1);
    let (through_calls, text) = all.split_at(at);
    std::fs::write(&calls, through_calls).unwrap_or_else(|e| panic!("{}: {e}", calls.display()));
    app.release("calls");
    app.hold("end");
    let reply = "turn:8918627d-b836-4c67-9287-02ee4f151edf";
    app.pump_until("the final text continuing the settled reply", |rt| rt.state.session().transcript_view().extension(reply).is_some());
    app.release("end");
    let frames = Cell::new(0);
    app.pump_until("the turn ended", |rt| {
        frames.set(frames.get() + 1);
        assert!(footer_of(rt, reply).is_empty(), "frame {}: no footer above the live text", frames.get());
        rt.state.session().turn() == TurnActivity::Idle
    });
    for _ in 0..30 {
        let more = app.rt.frame(FRAME);
        assert!(app.rt.state.session().transcript_view().extension(reply).is_some(), "the file still lacks the text");
        assert!(footer_of(&app.rt, reply).is_empty(), "no footer while the text is live");
        if !more {
            break;
        }
    }
    append(&session_file(&app.root, app.id(HOSTED)), text);
    app.pump_until("the file holding the text", |rt| {
        rt.state.session().transcript_view().extension(reply).is_none() && !footer_of(rt, reply).is_empty()
    });
    settle(&mut app.rt);
    let footers = footer_of(&app.rt, reply);
    assert_eq!(footers.len(), 1, "one footer: {footers:?}");
    let blocks = app.rt.elements().into_iter().filter(|e| !e.exiting && e.path.contains(reply) && e.path.contains("/blocks/"));
    let bottom = blocks.map(|e| e.rect[1] + e.rect[3]).fold(f32::MIN, f32::max);
    assert!(footers[0][1] >= bottom - 0.5, "below the final text: {:?} under {bottom}", footers[0]);
}

/// The height row `key` was last measured at, its gap included.
fn measured_h(rt: &Runtime<WindowShell>, key: &str) -> Option<f32> {
    let tv = rt.state.session().transcript_view();
    let row = tv.rows().iter().chain(tv.live_rows()).find(|r| r.key == key)?;
    Some(tv.heights.height(row, tv.turns().get(row.turn)))
}

/// `TRACE`'s fourth text delta: the reply's first text streams live before it.
const MID_TEXT: &str = "67446cf5-2676-4638-98ac-6a3acb2824ca";

/// A new session's file starts with its first prompt's line while the reply still streams, as `TRACE` times it: the
/// prompt, first in the list, keeps its height as the file takes it over, and as the reply settles after it.
#[test]
fn a_new_sessions_first_prompt_keeps_its_height_as_the_file_takes_it_over_mid_reply() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let (opening, rest) = (dir.path().join("prompt.jsonl"), dir.path().join("rest.jsonl"));
    let (o, r) = (opening.display().to_string(), rest.display().to_string());
    let play = Replay::new(TRACE)
        .hold("prompt", MID_TEXT)
        .flags(&["--append", &o, "--before", MID_TEXT])
        .hold("settle", BEFORE_RESULT)
        .flags(&["--append", &r, "--before", BEFORE_RESULT]);
    let mut app = Seed::new().copied().size(ccm_ui::tokens::MIN_WINDOW).replay_any(play).start();
    let cwd = app.listed(HOSTED).cwd.unwrap_or_default();
    app.rt.update(|s, _| s.session_mut().new_session(&cwd));
    app.pump_until("the start screen", |rt| elements(rt).has("start-title"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Go on.");
    enter(&mut app.rt);
    app.hold("prompt");
    let wire = std::fs::read_to_string(app.config.path().join("cli/stdin-any-claude.log")).unwrap_or_default();
    let all = trace_lines(None, &wire, &cwd, None);
    let Some((first, after)) = all.split_once('\n') else { panic!("no prompt line in {all}") };
    for (file, text) in [(&opening, format!("{first}\n")), (&rest, after.to_owned())] {
        std::fs::write(file, text).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    }
    app.pump_until("the prompt and reply drawn live", |rt| rt.state.session().transcript_view().live_rows().len() >= 2);
    settle(&mut app.rt);
    let tv = app.rt.state.session().transcript_view();
    assert!(tv.rows().is_empty(), "no file yet: {:?}", tv.rows().iter().map(|r| &r.key).collect::<Vec<_>>());
    let prompt = tv.live_rows()[0].key.clone();
    let Some(h0) = measured_h(&app.rt, &prompt) else { panic!("the live prompt measured") };
    let frames = Cell::new(0);
    let holds = |rt: &Runtime<WindowShell>| {
        frames.set(frames.get() + 1);
        let h = measured_h(rt, &prompt);
        assert!(h.is_some_and(|h| (h - h0).abs() <= 0.5), "frame {}: {prompt} went from {h0} to {h:?} high", frames.get());
    };
    app.release("prompt");
    let settled = |rt: &Runtime<WindowShell>| rt.state.session().transcript_view().rows().first().is_some_and(|r| r.key == prompt);
    landed(&mut app);
    app.pump_until("the file holding the prompt", |rt| {
        holds(rt);
        settled(rt)
    });
    assert!(is_live(&app.rt), "the reply still streams below the settled prompt");
    settle_with(|dt| {
        let more = app.rt.frame(dt);
        holds(&app.rt);
        more
    });
    app.hold("settle");
    app.release("settle");
    app.pump_until("the file holding the ended turn", |rt| {
        holds(rt);
        !is_live(rt) && rt.state.session().turn() == TurnActivity::Idle
    });
    settle_with(|dt| {
        let more = app.rt.frame(dt);
        holds(&app.rt);
        more
    });
}

/// Frames on once the replay wrote the shown new session's file, which the backend lists only once it looks again.
fn landed(app: &mut TestApp) {
    let Some(id) = app.rt.state.session().active_id().cloned() else { panic!("no session shown") };
    let (projects, name) = (app.root.join("claude/projects"), format!("{id}.jsonl"));
    let written = || std::fs::read_dir(&projects).into_iter().flatten().flatten().any(|d| d.path().join(&name).is_file());
    assert!(ccm_core::timing::poll_until(crate::test_app::NEVER, written), "no {name} under {}", projects.display());
    app.backend.poll_now();
}

/// A compaction boundary with no summary as `HOSTED`'s last line: the divider the next prompt sits under.
fn compacted(root: &Path, ids: &mut Ids) {
    let file = session_file(root, &ids[HOSTED]);
    let stored = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let Some(last) = stored.lines().rev().find_map(|l| serde_json::from_str::<Value>(l).ok()) else {
        panic!("{} is empty", file.display())
    };
    let line = json!({
        "type": "system",
        "subtype": "compact_boundary",
        "content": "Conversation compacted",
        "compactMetadata": { "trigger": "manual", "preTokens": 5000 },
        "uuid": "00000000-0000-4000-8000-0000000c0a11",
        "parentUuid": null,
        "logicalParentUuid": last["uuid"],
        "timestamp": last["timestamp"],
        "cwd": last["cwd"],
        "sessionId": last["sessionId"],
        "isSidechain": false,
    });
    append(&file, &format!("{line}\n"));
}

/// A prompt sent under a compaction divider that draws no summary keeps its height as the file takes it over.
#[test]
fn a_live_prompt_under_a_compaction_divider_hands_over_in_place() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let lines = dir.path().join("settle.jsonl");
    let mut app = sent(Seed::new().copy(compacted).size(ccm_ui::tokens::MIN_WINDOW), settling(&lines), "Go on.", Running);
    let tv = app.rt.state.session().transcript_view();
    let divider = tv.rows().last().and_then(|r| tv.turns().get(r.turn)).map(|t| &t.kind);
    assert!(matches!(divider, Some(TurnKind::Compaction { .. })), "the settled rows end in the divider: {divider:?}");
    hold_before_result(&mut app, &lines);
    app.pump_until("the reply drawn live", |rt| rt.state.session().transcript_view().live_rows().len() >= 2);
    settle(&mut app.rt);
    holds_through_the_hand_over(&mut app, "under a compaction divider");
}
