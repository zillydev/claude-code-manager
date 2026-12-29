//! What a read shows of a turn or of a session.

use std::collections::BTreeMap;

use ccm_core::http::Method;
use ccm_core::wire::Wire;
use ccm_domain::backend::chat::ChatEvent;
use claude_code_manager_core::store::opencode::ids::part_uuid;
use serde_json::{Value, json};

use super::super::played::Played;
use super::super::rig::spec;
use super::{Chat, FOLDER, SES, id};

/// The one reply of the running turn as a read shows it after a drop.
fn read_after_a_drop(before: &[(&str, Value)], row: Value) -> Chat {
    let mut chat = Chat::running(spec(true));
    chat.event("step.started", json!({"assistantMessageID": "msg_a", "model": {"providerID": "stub", "id": "m"}}));
    for (kind, data) in before {
        chat.event(kind, data.clone());
    }
    chat.played.down(false);
    chat.skip();
    let mut reply = json!({"id": "msg_a", "type": "assistant", "time": {"created": 1010}, "model": {"providerID": "stub", "id": "m"}});
    reply.as_object_mut().unwrap().extend(row.as_object().unwrap().clone());
    chat.reads(
        "message",
        json!([reply, {"id": chat.message("p1"), "type": "user", "time": {"created": 1005}, "metadata": {"ccm": {"prompt": "p1"}}}]),
    );
    chat.busy(1003, true);
    chat.played.up("1");
    chat
}

#[test]
fn a_reply_read_in_the_middle_is_drawn_from_where_it_is() {
    let text =
        |text: &str, over: bool| json!({"type": "text", "text": text, "time": if over { json!({"completed": 1011}) } else { json!({}) }});
    let mut chat = read_after_a_drop(&[], json!({"content": [text("done", true), text("on it", false)]}));
    assert_eq!(chat.told(), ["block msg_a 1"], "the finished part is the transcript's");
    chat.event("text.started", json!({"assistantMessageID": "msg_a", "ordinal": 1}));
    assert_eq!(chat.told(), Vec::<String>::new(), "it is drawn already");
    let call = |status: &str| json!({"type": "tool", "id": "call_1", "name": "shell", "state": {"status": status, "input": {}}});
    let mut chat = read_after_a_drop(&[], json!({"content": [call("streaming")]}));
    assert_eq!(chat.told(), ["block msg_a 0"], "its input is still being written");
    let started = [("tool.input.started", json!({"assistantMessageID": "msg_a", "id": "call_1", "name": "shell"}))];
    let mut chat = read_after_a_drop(&started, json!({"content": [call("streaming")], "error": {"type": "aborted", "message": "cut"}}));
    assert_eq!(chat.told(), ["close msg_a 0"], "nothing more comes of a reply that failed");
}

#[test]
fn a_session_nobody_picked_a_model_for_runs_on_its_last_replys() {
    let model = |chat: &Chat| {
        let last = chat.played.events.iter().rev().find_map(|e| if let ChatEvent::Settings(s) = e { Some(s.model.clone()) } else { None });
        last.flatten()
    };
    let mut chat = Chat::new(spec(true));
    let default = model(&chat);
    chat.reads("message", json!([{"id": "msg_a", "type": "assistant", "model": {"providerID": "other", "id": "last"}, "time": {"created": 5, "completed": 6}}]));
    chat.played.down(false);
    chat.played.up("1");
    assert_ne!(default, model(&chat));
    assert_eq!(model(&chat).as_deref(), Some("other/last"));
}

#[test]
fn an_output_the_service_no_longer_has_is_not_asked_for_again() {
    let mut chat = Chat::running(spec(true));
    chat.event("step.started", json!({"assistantMessageID": "msg_a", "model": {"providerID": "stub", "id": "m"}}));
    chat.event("tool.input.started", json!({"assistantMessageID": "msg_a", "id": "call_1", "name": "shell"}));
    chat.event("tool.progress", json!({"assistantMessageID": "msg_a", "id": "call_1", "metadata": {"shellID": "sh_1"}}));
    assert_eq!(chat.tick(), 250);
    let call = chat.played.calls.last().unwrap().clone();
    assert!(call.path.contains("/shell/sh_1/output"), "{}", call.path);
    chat.played.reply(call.id, 404, json!({"message": "gone"}));
    assert_eq!(chat.played.wire.due(), None);
}

#[test]
fn a_reply_says_what_the_turn_answered_and_ends_as_its_model_call_does() {
    let answer = |chat: &Chat| {
        chat.played.events.iter().rev().find_map(|e| if let ChatEvent::TurnEnded { text, .. } = e { Some(text.clone()) } else { None })
    };
    let mut chat = Chat::running(spec(true));
    let of = |more: Value| {
        let mut data = json!({"assistantMessageID": "msg_a", "ordinal": 0, "model": {"providerID": "stub", "id": "m"}});
        data.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        data
    };
    for (kind, more) in
        [("step.started", json!({})), ("step.started", json!({})), ("text.started", json!({})), ("text.delta", json!({"delta": "hi"}))]
    {
        chat.event(kind, of(more));
    }
    let started = chat.played.events.iter().filter(|e| matches!(e, ChatEvent::StreamStart { .. })).count();
    assert_eq!(started, 1, "a try that streamed nothing is the same message");
    chat.skip();
    chat.event("step.failed", of(json!({"error": {"type": "provider.internal", "message": "x"}})));
    assert_eq!(chat.told(), ["close msg_a 0"]);
    chat.event("execution.succeeded", json!({}));
    assert_eq!((answer(&chat), chat.told()), (Some(Some("hi".into())), vec!["end true".to_owned(), "p1 Completed".into(), "idle".into()]));
    let done = json!({"type": "text", "text": "read", "time": {}});
    let mut chat = read_after_a_drop(&[], json!({"content": [done], "time": {"created": 1010, "streamed": 1012}}));
    assert_eq!(chat.told(), Vec::<String>::new(), "all of it was streamed, so it is the transcript's");
    chat.event("execution.succeeded", json!({}));
    assert_eq!(answer(&chat), Some(Some("read".into())));
}

#[test]
fn a_call_is_told_from_the_next_messages_which_has_the_same_id() {
    let mut chat = Chat::running(spec(true));
    for (message, exit) in [("msg_a", 0), ("msg_b", 3)] {
        let of = |more: Value| {
            let mut data = json!({"assistantMessageID": message, "id": "call_0"});
            data.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            data
        };
        chat.event("step.started", of(json!({"model": {"providerID": "stub", "id": "m"}})));
        chat.event("tool.input.started", of(json!({"name": "shell"})));
        chat.event("tool.progress", of(json!({"metadata": {"shellID": format!("sh_{exit}")}})));
        chat.event("tool.success", of(json!({"content": [], "metadata": {"exit": exit}})));
    }
    let done = chat
        .played
        .events
        .iter()
        .filter_map(|e| if let ChatEvent::ToolDone { tool_id, is_error } = e { Some((tool_id.clone(), *is_error)) } else { None });
    assert_eq!(done.collect::<Vec<_>>(), [(part_uuid("msg_a", 0).to_string(), false), (part_uuid("msg_b", 0).to_string(), true)]);
    chat.job("sh_3", SES, "running");
    let tasks =
        chat.played.events.iter().rev().find_map(|e| if let ChatEvent::BackgroundTasks { tasks } = e { Some(tasks.clone()) } else { None });
    assert_eq!(tasks.unwrap()[0].tool_use_id, Some(part_uuid("msg_b", 0).to_string()));
}

/// Calls whose command runs, each with its shell.
fn commands(calls: &[(&str, &str)]) -> Vec<(&'static str, Value)> {
    let started = calls.iter().flat_map(|(call, shell)| {
        [
            ("tool.input.started", json!({"assistantMessageID": "msg_a", "id": call, "name": "shell"})),
            ("tool.progress", json!({"assistantMessageID": "msg_a", "id": call, "metadata": {"shellID": shell}})),
        ]
    });
    started.collect()
}

fn stored(status: &str) -> Value {
    json!({"content": [{"type": "tool", "id": "call_1", "name": "shell", "state": {"status": status, "input": {}, "metadata": {"shellID": "sh_1"}}}]})
}

#[test]
fn a_command_that_runs_over_a_drop_is_read_on() {
    let mut known = read_after_a_drop(&commands(&[("call_1", "sh_1")]), stored("running"));
    let mut unknown = read_after_a_drop(&[], stored("running"));
    for chat in [&mut known, &mut unknown] {
        let before = chat.count("/shell/sh_1/output");
        assert_eq!((chat.tick(), chat.count("/shell/sh_1/output")), (250, before + 1));
    }
    let mut over = read_after_a_drop(&[], stored("completed"));
    over.starts("call_1", "sh_1");
    assert_eq!(over.played.wire.due(), None, "it ended, though its start is heard of only now");
}

#[test]
fn each_commands_output_is_asked_for_once_at_a_time_and_again_if_the_answer_was_lost() {
    let mut chat = Chat::running(spec(true));
    chat.event("step.started", json!({"assistantMessageID": "msg_a", "model": {"providerID": "stub", "id": "m"}}));
    for (kind, data) in commands(&[("call_1", "sh_1")]) {
        chat.event(kind, data);
    }
    chat.tick();
    let first = chat.played.calls.last().unwrap().id;
    for (kind, data) in commands(&[("call_2", "sh_2")]) {
        chat.event(kind, data);
    }
    chat.tick();
    assert_eq!((chat.count("/sh_1/output"), chat.count("/sh_2/output")), (1, 1), "the first is not answered yet");
    chat.played.reply(first, 0, Value::Null);
    chat.tick();
    assert_eq!((chat.count("/sh_1/output"), chat.count("/sh_2/output")), (2, 1));
    // A stream that ends takes the calls under way with it.
    chat.reads("message", json!([]));
    chat.played.down(false);
    chat.played.up("1");
    chat.tick();
    assert_eq!((chat.count("/sh_1/output"), chat.count("/sh_2/output")), (3, 2));
}

/// A prompt only moves from the inbox to the messages, and what the session says of its turn has to be the newest.
#[test]
fn a_look_reads_the_inbox_then_the_messages_then_the_session() {
    let mut chat = Chat::running(spec(true));
    chat.stop();
    let looked = chat.played.calls[chat.done.0..].iter().filter(|c| c.method == Method::Get);
    let read: Vec<&str> = looked.map(|c| c.path.split('?').next().unwrap().trim_start_matches(&format!("/api/session/{SES}"))).collect();
    assert_eq!(read, ["/inbox", "/message", ""]);
}

#[test]
fn a_session_is_read_back_to_the_last_end_known_and_no_further() {
    let row = |id: &str, kind: &str, created: i64| json!({"id": id, "type": kind, "time": {"created": created}});
    let page = |rows: Value| json!({"data": rows, "cursor": {"next": "more"}});
    let ended = page(json!([row("msg_2", "user", 900), row("msg_1", "idle", 800)]));
    let shape = "/api/session/*/message".to_owned();
    let mut played = Played::with(SES, FOLDER, spec(true), BTreeMap::from([(shape.clone(), ended)]));
    let further = |played: &Played| played.calls.iter().filter(|c| c.path.contains("cursor=more")).count();
    played.down(false);
    played.up("1");
    assert_eq!(further(&played), 0);
    played.reads.insert(shape, page(json!([row("msg_3", "user", 950)])));
    played.down(false);
    played.up("1");
    assert_eq!(further(&played), 1, "the end is not on this page");
}

#[test]
fn a_turn_that_followed_a_terminals_is_ours_alone() {
    let mut chat = Chat::new(spec(true));
    chat.send("p1");
    chat.played.down(false);
    let ours = json!({"id": chat.message("p1"), "type": "user", "time": {"created": 1100}, "metadata": {"ccm": {"prompt": "p1"}}});
    let theirs = json!({"id": "msg_0", "type": "user", "time": {"created": 1050}});
    let end = json!({"id": id("msg", 1090, 0), "type": "idle", "outcome": "succeeded", "time": {"created": 1090}});
    chat.reads("message", json!([ours, end, theirs]));
    chat.busy(1100, true);
    chat.played.now = 1200;
    chat.played.up("1");
    chat.skip();
    chat.asks(1, SES);
    assert_eq!(chat.did(), ["reply per 1"]);
}

#[test]
fn prompts_gone_unheard_come_back_the_newest_first() {
    let mut chat = Chat::running(spec(true));
    for name in ["p2", "p3"] {
        chat.send(name);
        chat.arrives(name);
    }
    chat.played.down(false);
    chat.skip();
    chat.played.up("1");
    assert_eq!(chat.told(), ["p3 Cancelled", "p2 Cancelled"]);
}

#[test]
fn a_resync_begun_anew_keeps_what_it_heard_and_forgets_what_it_asked() {
    let mut chat = Chat::new(spec(true));
    chat.busy(1500, false);
    chat.played.now = 1600;
    chat.played.down(false);
    chat.played.up("1");
    chat.event("renamed", json!({"title": "New"}));
    assert_eq!(chat.told(), Vec::<String>::new(), "who runs the turn is not known yet");
    chat.busy(1500, true);
    chat.tick();
    assert!(chat.told().contains(&"named New".to_owned()));
    let mut chat = Chat::new(spec(true));
    chat.played.down(false);
    for _ in 0..2 {
        chat.played.asleep = Some(Vec::new());
        chat.played.up("1");
        let job = chat.played.calls.iter().rfind(|c| c.path.contains("/experimental/job")).unwrap().id;
        chat.played.reply(job, 0, Value::Null);
        if chat.count("/experimental/job") < 3 {
            chat.played.down(false);
        }
    }
    let before = chat.count("/experimental/job");
    chat.tick();
    assert_eq!(chat.count("/experimental/job"), before + 1, "the read of the stream that ended is nobody's");
}
