//! Invariants over every recorded session, and over a fresh capture: each streamed block settles into its recorded
//! line after its stop, its streamed text is the settled text, every request Claude sends is answered once, deltas move
//! no activity, and junk never panics.

use std::collections::{BTreeMap, HashMap};

use ccm_core::claude::Translator;
use ccm_domain::backend::chat::{BlockKind, ChatEvent};
use ccm_domain::machines::host::LiveTurn;
use serde_json::Value;

use super::{Recording, all_recordings, events, parsed, recording, replay};

/// The main thread's recorded block lines: neither a synthetic error message nor a local command's output.
fn recorded_blocks(rec: &Recording) -> Vec<Value> {
    rec.stdout()
        .map(parsed)
        .filter(|v| v["type"] == "assistant" && v["parent_tool_use_id"].is_null())
        .filter(|v| v["is_api_error_message"] != true && v.get("local_command_source").is_none())
        .collect()
}

#[test]
fn every_block_settles_into_its_recorded_line_after_it_stops() {
    all_recordings().iter().for_each(blocks_settle_after_they_stop);
}

fn blocks_settle_after_they_stop(rec: &Recording) {
    let events = events(rec);
    let mut stopped: Vec<(String, u32)> = Vec::new();
    let mut settled = Vec::new();
    for e in &events {
        match e {
            ChatEvent::BlockStop { message_id, index } => stopped.push((message_id.clone(), *index)),
            ChatEvent::Settled { message_id, index, uuid } => {
                let streamed = events.iter().any(|s| matches!(s, ChatEvent::StreamStart { message_id: m, .. } if m == message_id));
                let key = (message_id.clone(), *index);
                assert!(!streamed || stopped.contains(&key), "{}: {key:?} settled before it stopped", rec.name);
                settled.push(uuid.clone());
            }
            _ => {}
        }
    }
    let recorded: Vec<String> = recorded_blocks(rec).iter().map(|v| v["uuid"].as_str().unwrap_or_default().to_string()).collect();
    assert_eq!(settled, recorded, "{}", rec.name);
}

#[test]
fn a_blocks_streamed_text_and_input_are_what_settles() {
    all_recordings().iter().for_each(streamed_is_settled);
}

fn streamed_is_settled(rec: &Recording) {
    let events = events(rec);
    let mut kinds: HashMap<(String, u32), (BlockKind, Option<String>)> = HashMap::new();
    let mut text: BTreeMap<String, String> = BTreeMap::new();
    let mut input: BTreeMap<String, String> = BTreeMap::new();
    let mut live = LiveTurn::new();
    let mut completed = HashMap::new();
    for e in &events {
        live.apply(e);
        match e {
            ChatEvent::BlockStart { message_id, index, block, tool_id, .. } => {
                kinds.insert((message_id.clone(), *index), (*block, tool_id.clone()));
            }
            ChatEvent::Delta { message_id, index, text: t } => match kinds.get(&(message_id.clone(), *index)) {
                Some((BlockKind::Text, _)) => text.entry(message_id.clone()).or_default().push_str(t),
                Some((BlockKind::ToolUse, Some(id))) => input.entry(id.clone()).or_default().push_str(t),
                _ => {}
            },
            ChatEvent::BlockStop { message_id, index } => {
                let call = live.blocks().iter().find(|b| b.message_id == *message_id && b.index == *index).unwrap();
                if let Some(id) = &call.tool_id {
                    completed.insert(id.clone(), call.text.clone());
                }
            }
            _ => {}
        }
    }
    let blocks = recorded_blocks(rec);
    for (id, streamed) in &text {
        let settled: String = blocks
            .iter()
            .filter(|v| v["message"]["id"] == id.as_str() && v["message"]["content"][0]["type"] == "text")
            .filter_map(|v| v["message"]["content"][0]["text"].as_str())
            .collect();
        assert_eq!(*streamed, settled, "{}: message {id}", rec.name);
    }
    let saved: HashMap<_, _> = rec
        .file
        .iter()
        .map(|s| parsed(s))
        .filter(|v| v["type"] == "assistant")
        .map(|line| (line["uuid"].as_str().unwrap().to_owned(), line))
        .collect();
    for line in &blocks {
        let block = &line["message"]["content"][0];
        if block["type"] != "tool_use" {
            continue;
        }
        let id = block["id"].as_str().unwrap();
        let file = saved.get(line["uuid"].as_str().unwrap());
        if block["name"] == "Bash" && (completed.contains_key(id) || input.contains_key(id)) {
            assert_eq!(parsed(&completed[id]), block["input"], "{}: Bash input at BlockStop for {id}", rec.name);
            if let Some(file) = file {
                let call = &file["message"]["content"][0];
                assert_eq!(call["id"], block["id"], "{}: saved Bash tool id", rec.name);
                assert_eq!(call["input"], block["input"], "{}: saved Bash input", rec.name);
            }
        }
        let Some(streamed) = input.get(id) else { continue };
        check_streamed_fields(&rec.name, &parsed(streamed), block, file);
    }
}

fn check_streamed_fields(name: &str, streamed: &Value, block: &Value, file: Option<&Value>) {
    // The settled input may add defaults the model never streamed (Edit's replace_all).
    for (key, value) in streamed.as_object().unwrap() {
        let settled = block["input"].get(key);
        if Some(value) != settled && block["name"] == "Bash" && key == "command" {
            // Accept only the exact recorded rewrite, corroborated by the session line's own working directory.
            let cwd = file.and_then(|v| v["cwd"].as_str()).expect("a rewritten command needs its recorded cwd");
            let command = settled.and_then(Value::as_str).expect("the saved call must name the command");
            assert_eq!(value, &format!("cd {cwd} && {command}"), "{name}: command");
        } else {
            assert_eq!(Some(value), settled, "{name}: {key}");
        }
    }
}

#[test]
fn every_request_claude_sends_is_answered_once() {
    all_recordings().iter().for_each(requests_answered_once);
}

fn requests_answered_once(rec: &Recording) {
    let (_, fed) = replay(rec);
    let asked: Vec<Value> = rec.stdout().map(parsed).filter(|v| v["type"] == "control_request").collect();
    for ask in &asked {
        let id = &ask["request_id"];
        let replies = fed.iter().flat_map(|f| &f.replies).map(|r| parsed(r)).filter(|r| r["response"]["request_id"] == *id).count();
        let cards = fed
            .iter()
            .flat_map(|f| &f.events)
            .filter(|e| matches!(e, ChatEvent::Request { card } if card.id == id.as_str().unwrap_or_default()))
            .count();
        let user = ask["request"]["subtype"] == "can_use_tool";
        assert_eq!((cards, replies), if user { (1, 0) } else { (0, 1) }, "{}: {ask}", rec.name);
    }
}

#[test]
fn a_line_of_deltas_moves_no_activity() {
    all_recordings().iter().for_each(deltas_move_no_activity);
}

fn deltas_move_no_activity(rec: &Recording) {
    for f in replay(rec).1 {
        let mut moved = f.events.iter().filter(|e| !matches!(e, ChatEvent::Activity { .. })).peekable();
        let deltas = moved.peek().is_some() && moved.all(|e| matches!(e, ChatEvent::Delta { .. } | ChatEvent::ToolInput { .. }));
        let activity = f.events.iter().any(|e| matches!(e, ChatEvent::Activity { .. }));
        assert!(!(deltas && activity), "{}: {:?}", rec.name, f.events);
        let at = f.events.iter().position(|e| matches!(e, ChatEvent::Activity { .. }));
        assert!(at.is_none_or(|at| at + 1 == f.events.len()), "{}: a line's activity comes last", rec.name);
    }
}

#[test]
fn a_turn_names_its_prompts_on_its_first_message_only() {
    let starts = |name: &str| -> Vec<Vec<String>> {
        events(&recording(name))
            .into_iter()
            .filter_map(|e| match e {
                ChatEvent::StreamStart { prompts, .. } => Some(prompts.into_iter().map(|p| p.0).collect()),
                _ => None,
            })
            .collect()
    };
    let rec = recording("queue-send-now-all");
    let together = vec![rec.prompt("Reply with exactly: now-b"), rec.prompt("Reply with exactly: now-c")];
    assert!(starts("queue-send-now-all").contains(&together), "two prompts taken together are one turn's");
    let reply = starts("turn-reply");
    assert!(reply[0].len() == 1 && reply[1..].iter().all(Vec::is_empty), "{reply:?}");
    assert!(starts("background").last().is_some_and(Vec::is_empty), "a follow-up Claude starts itself names none");
}

#[test]
fn a_text_block_cut_by_an_interrupt_settles_after_its_stop() {
    let rec = recording("turn-interrupt-text");
    let events = events(&rec);
    let cut = recorded_blocks(&rec).pop().unwrap_or_default()["uuid"].as_str().unwrap_or_default().to_string();
    let stop = events.iter().rposition(|e| matches!(e, ChatEvent::BlockStop { index: 1, .. }));
    let settled = events.iter().position(|e| matches!(e, ChatEvent::Settled { uuid, .. } if *uuid == cut));
    assert!(matches!((stop, settled), (Some(s), Some(m)) if s < m), "the line Claude sent before the stop waits for it: {events:?}");
}

#[test]
fn subagent_lines_and_junk_make_no_events() {
    let mut t = Translator::new(&recording("question").session(), None);
    let sub = r#"{"type":"stream_event","parent_tool_use_id":"toolu_1","event":{"type":"message_start","message":{"id":"m"}}}"#;
    assert!(t.feed(sub, 0).events.is_empty());
    for junk in ["", "{", "null", "[1,2]", r#"{"type":7}"#, r#"{"type":"stream_event","event":{"type":"content_block_delta"}}"#] {
        assert_eq!(t.feed(junk, 0), Default::default(), "{junk:?}");
    }
    let rec = recording("tools-parallel");
    for line in rec.stdout() {
        for cut in (0..line.len()).step_by(97).filter(|c| line.is_char_boundary(*c)) {
            t.feed(&line[..cut], 0);
        }
    }
}

/// A capture `scripts/record` wrote holds the invariants every recording does: `CM_CAPTURE=<file> cargo test -p ccm-core
/// --test offline a_capture_holds -- --ignored`, run by scripts/tests/fidelity_test.sh and scripts/wire-canary.
#[test]
#[ignore]
fn a_capture_holds_every_recordings_invariants() {
    let path = std::env::var("CM_CAPTURE").unwrap_or_else(|_| panic!("CM_CAPTURE names a capture file"));
    let rec = Recording::load(&path, std::path::Path::new(&path));
    assert!(rec.hosted() && rec.stdout().next().is_some(), "{path}: a host's capture with stdout");
    super::wire::argv_is_ccms(&rec);
    blocks_settle_after_they_stop(&rec);
    streamed_is_settled(&rec);
    requests_answered_once(&rec);
    deltas_move_no_activity(&rec);
}
