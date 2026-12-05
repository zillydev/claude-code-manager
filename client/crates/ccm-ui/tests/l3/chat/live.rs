//! The transcript's live tail: a sent prompt draws at once under the key its settled row will have, a reply that
//! continues the file's last turn draws inside that turn's row, a delta moves only that row's revision (the list's
//! version and the settled rows stay), and once the file holds it all the settled rows take over: nothing is drawn
//! twice and nothing remounts. A live tool call heads its card as its settled row will, even with no input; a live
//! reply's head names the effort its settled one will, and real thinking (an empty block) draws no `∴` and no head. A
//! live card or `∴` line opens on a press while it streams and stays open once the file holds it, also when it continues
//! a turn of real thinking that draws no row yet. A streamed Edit a mode opens draws its diff, heading and lines, as soon
//! as its input is whole, and its settled card keeps that diff's state.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::hooks::{LIVE, SETTLE, STREAM};
use ccm_core::fake::{Beat, DriverScript, Reply};
use ccm_domain::backend::chat::{ChatCommand, ChatEvent};
use ccm_ui::State;
use ccm_ui::state::transcript::live::LiveRow;
use ccm_ui::state::transcript::{Part, Row, RowKind};
use rune::Runtime;

use super::{chats, enter, hosted, parked, settled, show, text_of};
use crate::session_rows::ns;
use crate::support::{data, elements, press_labelled, runtime_on, settle, sid, type_text};
use crate::transcript::first_idle;

fn keys(rows: &[Row]) -> Vec<String> {
    rows.iter().map(|r| r.key.clone()).collect()
}

fn no_key_twice(rt: &Runtime<State>) {
    let tv = rt.state.transcript_view();
    let settled = keys(tv.rows());
    for key in keys(tv.live_rows()) {
        assert!(!settled.contains(&key), "{key} drawn twice");
    }
}

#[test]
fn a_sent_prompt_draws_at_once_under_the_key_its_settled_row_takes() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = sid(first_idle());
    backend.hooks().hold(&id, LIVE);
    show(&mut rt, &id);
    type_text(&mut rt, "What changed?");
    enter(&mut rt);
    let Some(prompt) =
        chats(&backend).into_iter().find_map(|(_, c)| if let ChatCommand::Send { prompt, .. } = c { Some(prompt) } else { None })
    else {
        panic!("sent")
    };
    let key = format!("turn:{}", prompt.0);
    let tv = rt.state.transcript_view();
    let row = tv.live_rows().iter().find(|r| r.key == key);
    assert!(
        matches!(row.map(|r| &r.kind), Some(RowKind::Live(LiveRow::Prompt { text })) if text == "What changed?"),
        "{:?}",
        keys(tv.live_rows())
    );
    assert_eq!(tv.count(), tv.rows().len() + tv.live_rows().len());
    backend.hooks().release(&id, LIVE);
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    let tv = rt.state.transcript_view();
    assert!(keys(tv.rows()).contains(&key), "the settled prompt keeps the live row's key: {:?}", keys(tv.rows()));
    assert!(tv.live_rows().is_empty(), "{:?}", keys(tv.live_rows()));
}

#[test]
fn a_streamed_reply_grows_inside_the_last_turns_row_and_hands_over_without_a_rebuild() {
    let Some(backend) = FakeBackend::scenario("claude-streaming").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    let tv = rt.state.transcript_view();
    let Some(last) = tv.rows().last().map(|r| r.key.clone()) else { panic!("rows") };
    let Some(before) = tv.extension(&last).cloned() else { panic!("the reply continues {last}") };
    no_key_twice(&rt);
    let (version, rows) = (tv.version(), tv.rows().to_vec());

    backend.hooks().hold(&id, SETTLE);
    backend.hooks().release(&id, &format!("{STREAM}-2"));
    parked(&backend, &mut rt, &id, SETTLE);
    let tv = rt.state.transcript_view();
    let Some(after) = tv.extension(&last) else { panic!("still streaming into {last}") };
    assert!(after.blocks.iter().map(|b| b.text.len()).sum::<usize>() > before.blocks.iter().map(|b| b.text.len()).sum::<usize>());
    assert_ne!(after.rev, before.rev, "the delta moved the extension's revision");
    assert_eq!((tv.version(), tv.rows()), (version, rows.as_slice()), "the list and the settled rows stay as they were");

    backend.hooks().release(&id, SETTLE);
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    let tv = rt.state.transcript_view();
    assert!(tv.extension(&last).is_none() && tv.live_rows().is_empty(), "the file holds it all");
    no_key_twice(&rt);
}

#[test]
fn another_sessions_stream_runs_no_view_in_a_window_showing_a_quiet_one() {
    let Some(backend) = FakeBackend::scenario("claude-streaming").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let busy = hosted(&rt);
    let Some(quiet) = rt.state.rows().iter().map(|r| r.id.clone()).find(|id| *id != busy) else { panic!("a second session") };
    show(&mut rt, &quiet);
    settle(&mut rt);
    let rev = |rt: &Runtime<State>| rt.state.shared().chat_now(&busy).map_or(0, |c| c.rev);
    let Some(block) = rt.state.shared().chat_now(&busy).and_then(|c| c.live.blocks().iter().rfind(|b| !b.done).cloned()) else {
        panic!("{busy} streams a block")
    };
    let views = rt.state.view_stats.views();
    for n in 0..5 {
        let was = rev(&rt);
        let delta = ChatEvent::Delta { message_id: block.message_id.clone(), index: block.index, text: format!(" more {n}") };
        assert!(backend.hooks().inject_event(&busy, delta), "{busy}'s driver is running");
        // The host folds it on its own thread: frames until it lands, never a sleep.
        for _ in 0..10_000 {
            if rev(&rt) != was {
                break;
            }
            rt.frame(0.0);
        }
        assert_ne!(rev(&rt), was, "delta {n} reached the fold");
        rt.frame(0.0);
    }
    assert_eq!(rt.state.view_stats.views(), views, "the other session's deltas ran this window's view");
}

#[test]
fn a_live_tool_call_with_no_input_heads_its_card_as_its_settled_row_will() {
    let mut d = data("claude-streaming");
    let id = sid(&ns(0x201));
    d.scripts.insert(id.clone(), DriverScript::claude(vec![Reply::new(vec![Beat::tool("mcp__linear__list_teams", "", "No teams.")])]));
    d.live[0].hold = vec![SETTLE.into()];
    let backend = Arc::new(FakeBackend::from_data(d));
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &id);
    parked(&backend, &mut rt, &id, SETTLE);
    settle(&mut rt);
    let Some(last) = rt.state.transcript_view().rows().last().map(|r| r.key.clone()) else { panic!("rows") };
    let live = rt.state.transcript_view().extension(&last).is_some() || !rt.state.transcript_view().live_rows().is_empty();
    assert!(live, "the call is still live");
    assert_eq!(text_of(&rt, "tool-summary").as_deref(), Some("{}"));
    backend.hooks().release(&id, SETTLE);
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    assert_eq!(text_of(&rt, "tool-summary").as_deref(), Some("{}"), "the settled row heads it the same");
}

/// The idle Claude session of `claude-streaming`, playing `beats` for its next prompt, sent with `hold` set.
fn reply_on_idle(beats: Vec<Beat>, hold: &str) -> (Arc<FakeBackend>, Runtime<State>, ccm_domain::SessionId) {
    reply_on_idle_in("default", beats, hold)
}

/// `reply_on_idle` in appearance mode `mode`.
fn reply_on_idle_in(mode: &str, beats: Vec<Beat>, hold: &str) -> (Arc<FakeBackend>, Runtime<State>, ccm_domain::SessionId) {
    let mut d = data("claude-streaming");
    let id = sid(&ns(0x202));
    d.scripts.insert(id.clone(), DriverScript::claude(vec![Reply::new(beats)]));
    let backend = Arc::new(FakeBackend::from_data(d));
    let mut rt = runtime_on(Arc::clone(&backend));
    rt.update(|s, _| s.set_mode(mode));
    show(&mut rt, &id);
    backend.hooks().hold(&id, hold);
    type_text(&mut rt, "Which comes first?");
    enter(&mut rt);
    parked(&backend, &mut rt, &id, hold);
    settle(&mut rt);
    (backend, rt, id)
}

fn live_reply_key(rt: &Runtime<State>) -> Option<String> {
    let tv = rt.state.transcript_view();
    tv.live_rows().iter().find(|r| matches!(r.kind, RowKind::Live(LiveRow::Reply { .. }))).map(|r| r.key.clone())
}

#[test]
fn real_thinking_draws_no_head_and_the_live_head_names_the_effort() {
    let beats = vec![Beat::thinking(""), Beat::text("The cache comes first, then the index.")];
    let (backend, mut rt, id) = reply_on_idle(beats, SETTLE);
    assert_eq!(live_reply_key(&rt), None, "real thinking alone has no row: {:?}", keys(rt.state.transcript_view().live_rows()));
    assert!(!elements(&rt).has("therefore"), "and no ∴");

    backend.hooks().hold(&id, &format!("{STREAM}-1"));
    backend.hooks().release(&id, SETTLE);
    parked(&backend, &mut rt, &id, &format!("{STREAM}-1"));
    settle(&mut rt);
    let Some(key) = live_reply_key(&rt) else { panic!("the text draws live: {:?}", keys(rt.state.transcript_view().live_rows())) };
    let tree = elements(&rt);
    assert_eq!((tree.text_in(&key, "model"), tree.text_in(&key, "effort")), (Some("opus-4-5"), Some("high")), "{key}'s head");
    assert!(!tree.has("therefore"), "still no ∴");

    backend.hooks().release(&id, &format!("{STREAM}-1"));
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    let Some(row) = rt.state.transcript_view().rows().last().map(|r| r.key.clone()) else { panic!("rows") };
    assert_eq!(elements(&rt).text_in(&row, "effort"), Some("high"), "the settled head names the same");
    no_key_twice(&rt);
}

#[test]
fn a_summarized_thinking_block_is_its_collapsed_line_from_the_start() {
    let beats = vec![Beat::thinking("Weigh the cache before the index, since the index reads it."), Beat::text("The cache.")];
    let (_backend, rt, _id) = reply_on_idle(beats, &format!("{STREAM}-0"));
    let Some(key) = live_reply_key(&rt) else { panic!("the summary draws live") };
    let tree = elements(&rt);
    assert!(tree.text_in(&key, "summary").is_some_and(|s| s.starts_with("Weigh")), "{:?}", tree.text_in(&key, "summary"));
    assert_eq!(tree.text_in(&key, "therefore"), Some("∴"));
}

/// Whether the last settled row draws part `part` of block `at` open.
fn settled_open(rt: &Runtime<State>, at: usize, part: Part) -> bool {
    let tv = rt.state.transcript_view();
    matches!(tv.rows().last().map(|r| &r.kind), Some(RowKind::Turn(tr)) if tr.is_open(Some(at), part))
}

fn is_live(rt: &Runtime<State>) -> bool {
    let tv = rt.state.transcript_view();
    !tv.live_rows().is_empty() || tv.rows().last().is_some_and(|r| tv.extension(&r.key).is_some())
}

fn has_label(rt: &Runtime<State>, label: &str) -> bool {
    rt.elements().iter().any(|e| !e.exiting && e.label.as_deref() == Some(label))
}

const SUITE: &str = r#"{"command":"cargo test -p ccm-core"}"#;

#[test]
fn a_live_bash_call_opens_on_a_press_and_stays_open_once_it_settles() {
    let beats = vec![Beat::text("Running the suite."), Beat::tool("Bash", SUITE, "test result: ok. 12 passed")];
    let (backend, mut rt, id) = reply_on_idle(beats, &format!("{STREAM}-1"));
    assert!(is_live(&rt), "the call streams");
    press_labelled(&mut rt, "Show the Bash call");
    assert!(text_of(&rt, "script").is_some_and(|s| s.contains("cargo test -p ccm-core")), "the live card opens at once");
    assert!(has_label(&rt, "Hide the Bash call"));
    assert!(text_of(&rt, "no-result").is_none() && !has_label(&rt, "Show the output · no result"), "a running call says no result");

    backend.hooks().hold(&id, SETTLE);
    backend.hooks().release(&id, &format!("{STREAM}-1"));
    parked(&backend, &mut rt, &id, SETTLE);
    settle(&mut rt);
    assert!(is_live(&rt) && has_label(&rt, "Hide the Bash call"), "its block stopping keeps it open");

    backend.hooks().release(&id, SETTLE);
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    assert!(!is_live(&rt), "the file holds it all");
    assert!(settled_open(&rt, 1, Part::Input), "the settled card is the one the reader opened");
    assert!(text_of(&rt, "script").is_some_and(|s| s.contains("cargo test -p ccm-core")));
    assert!(text_of(&rt, "result").is_some_and(|s| s.starts_with("test result: ok.")), "{:?}", text_of(&rt, "result"));
    press_labelled(&mut rt, "Hide the Bash call");
    assert!(text_of(&rt, "script").is_none(), "and it still closes");
}

#[test]
fn a_live_reasoning_line_opens_on_a_press_and_stays_open_through_the_hand_over() {
    let beats = vec![Beat::thinking("Plan: run the suite, then read the failures."), Beat::tool("Bash", SUITE, "ok")];
    let (backend, mut rt, id) = reply_on_idle(beats, &format!("{STREAM}-0"));
    press_labelled(&mut rt, "Show the reasoning summary");
    assert!(has_label(&rt, "Hide the reasoning summary"), "the live ∴ line opens at once");

    backend.hooks().hold(&id, &format!("{STREAM}-1"));
    backend.hooks().release(&id, &format!("{STREAM}-0"));
    parked(&backend, &mut rt, &id, &format!("{STREAM}-1"));
    settle(&mut rt);
    assert!(settled_open(&rt, 0, Part::Thinking), "the file holds the ∴ line open: {:?}", keys(rt.state.transcript_view().rows()));
    assert!(has_label(&rt, "Hide the reasoning summary"));

    backend.hooks().release(&id, &format!("{STREAM}-1"));
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    assert!(settled_open(&rt, 0, Part::Thinking) && has_label(&rt, "Hide the reasoning summary"), "and once the turn ends");
}

#[test]
fn a_live_call_after_real_thinking_stays_open_on_its_block_and_keeps_its_key_once_it_settles() {
    let beats = vec![Beat::thinking(""), Beat::tool("Bash", SUITE, "ok")];
    let (backend, mut rt, id) = reply_on_idle(beats, &format!("{STREAM}-1"));
    assert!(rt.state.transcript_view().turns().last().is_some_and(|t| t.message_ids.len() == 1), "the file holds the thinking");
    let Some(key) = live_reply_key(&rt) else { panic!("the call draws live: {:?}", keys(rt.state.transcript_view().live_rows())) };
    assert!(key.starts_with("turn:"), "keyed as the turn it continues: {key}");
    press_labelled(&mut rt, "Show the Bash call");
    assert!(has_label(&rt, "Hide the Bash call"), "the live card opens at once");

    backend.hooks().hold(&id, SETTLE);
    backend.hooks().release(&id, &format!("{STREAM}-1"));
    parked(&backend, &mut rt, &id, SETTLE);
    settle(&mut rt);
    assert_eq!(live_reply_key(&rt).as_deref(), Some(key.as_str()), "its block stopping keeps its key");
    assert!(has_label(&rt, "Hide the Bash call"), "and keeps it open");

    backend.hooks().release(&id, SETTLE);
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    assert!(!is_live(&rt), "the file holds it all");
    assert_eq!(rt.state.transcript_view().rows().last().map(|r| r.key.clone()), Some(key), "the settled row takes the live row's key");
    assert!(settled_open(&rt, 1, Part::Input) && has_label(&rt, "Hide the Bash call"), "the settled card is the one the reader opened");
}

const EDIT: &str =
    r#"{"file_path":"/fake/code/web-app/src/cache.rs","old_string":"let hits = 0;\n","new_string":"let hits = cache.len();\n"}"#;

/// The one diff box the window draws, its heading, and the state the view draws it from.
fn edit_box(rt: &Runtime<State>) -> Option<(String, Option<String>, u64)> {
    let tree = elements(rt);
    let mut boxes = tree.0.iter().filter(|e| !e.exiting).filter_map(|e| e.key.as_deref()?.strip_suffix("-box"));
    let key = boxes.find(|k| k.starts_with("diff:"))?.to_owned();
    let heading = tree.text_in(&format!("{key}-box"), "heading").map(str::to_owned);
    let id = rt.state.transcript_view().diff_id(&key);
    Some((key, heading, id))
}

#[test]
fn a_streamed_edit_in_truncated_draws_its_diff_live_and_keeps_it_once_it_settles() {
    let beats = vec![Beat::text("Counting the cache."), Beat::tool("Edit", EDIT, "The file has been updated.")];
    let (backend, mut rt, id) = reply_on_idle_in("truncated", beats, &format!("{STREAM}-1"));
    assert!(is_live(&rt) && has_label(&rt, "Hide the Edit call"), "Truncated opens the streaming Edit");
    let streaming = edit_box(&rt);
    assert!(streaming.as_ref().is_none_or(|b| b.1.is_some()), "a box drawn mid-stream holds its heading: {streaming:?}");

    backend.hooks().hold(&id, SETTLE);
    backend.hooks().release(&id, &format!("{STREAM}-1"));
    parked(&backend, &mut rt, &id, SETTLE);
    settle(&mut rt);
    assert!(is_live(&rt), "the call is still live");
    let Some((key, heading, live_id)) = edit_box(&rt) else { panic!("its whole input draws as a diff") };
    assert!(heading.as_deref().is_some_and(|h| h.contains("cache.rs")), "the live diff draws its heading: {heading:?}");
    assert!(elements(&rt).texts_under(&key).iter().any(|t| t.contains("cache.len()")), "and its lines");

    backend.hooks().release(&id, SETTLE);
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    assert!(!is_live(&rt), "the file holds it all");
    let Some((settled_key, heading, settled_id)) = edit_box(&rt) else { panic!("the settled card draws the diff") };
    assert!(heading.as_deref().is_some_and(|h| h.contains("cache.rs")), "{heading:?}");
    assert_eq!((settled_key, settled_id), (key, live_id), "the settled card keeps the live diff's key and state");
}
