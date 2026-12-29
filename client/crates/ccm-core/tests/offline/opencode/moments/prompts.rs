//! A prompt between the send and its turn.

use ccm_core::service_driver::Holder;
use ccm_core::wire::Wire;
use ccm_domain::backend::chat::ChatEvent;
use serde_json::{Value, json};

use super::super::rig::spec;
use super::{Chat, SES, id};

#[test]
fn a_steer_goes_at_once_into_the_turn_its_first_prompt_started() {
    let mut chat = Chat::running(spec(true));
    let calls = chat.count("");
    chat.send("p2");
    assert_eq!((chat.count("") - calls, chat.did()), (1, vec!["post p2".to_owned()]), "the turn is known, so nothing is read");
    chat.arrives("p2");
    chat.taken("p2");
    assert_eq!(chat.told(), ["p2 Steering", "p2 Steered"]);
}

fn editor(started_ms: i64) -> Vec<Holder> {
    vec![Holder { pid: 7, started_ms, name: "opencode acp".into() }]
}

#[test]
fn what_another_program_keeps_from_running_comes_back_the_newest_first() {
    let mut chat = Chat::new(spec(true));
    chat.send("p1");
    chat.arrives("p1");
    chat.busy(1500, false);
    chat.played.now = 1600;
    let reads = chat.count("");
    chat.send("p2");
    chat.send("p3");
    assert_eq!(chat.count("") - reads, 2, "the session and who runs it, once for both");
    chat.tick();
    chat.skip();
    chat.holders(editor(1));
    assert_eq!(chat.did(), ["withdraw p1"], "it was there first, and waits as well");
    let refused = "OpenCode is working on this session in another program (opencode acp, pid 7). Send again when it has finished.";
    assert_eq!(chat.told(), ["p3 Cancelled", "p2 Cancelled", refused]);
}

#[test]
fn nothing_goes_out_while_a_newer_turn_than_the_one_known_is_somebodys() {
    let mut chat = Chat::new(spec(true));
    chat.played.asleep = Some(Vec::new());
    chat.busy(1500, false);
    chat.send("p1");
    chat.event_at(1200, "execution.started", json!({}));
    chat.played.now = 1600;
    chat.played.wake();
    chat.send("p2");
    assert_eq!(chat.did(), Vec::<String>::new(), "the turn from 1200 is over, though that was not heard");
    chat.tick();
    chat.holders(editor(1300));
    assert_eq!(chat.did(), Vec::<String>::new());
    assert_eq!(chat.told()[..3], ["running", "p2 Cancelled", "p1 Cancelled"]);
}

#[test]
fn a_lost_prompt_is_not_posted_again_before_the_session_is_read_nor_after_a_stop() {
    let mut chat = Chat::new(spec(true));
    chat.send("p1");
    chat.answer("/prompt", 0, Value::Null);
    chat.skip();
    chat.busy(chat.played.now, false);
    chat.tick();
    assert_eq!(chat.did(), Vec::<String>::new(), "an editor's turn runs by now");
    chat.stop();
    assert_eq!(chat.did(), ["withdraw p1", "interrupt"], "it may have arrived after all");
    chat.tick();
    chat.played.holders = None;
    assert_eq!(chat.did(), Vec::<String>::new());
}

#[test]
fn a_command_is_known_by_the_first_unsigned_prompt_after_it() {
    let mut chat = Chat::new(spec(true));
    chat.played.now = 2000;
    chat.prompt("p1", "/hello you");
    chat.played.down(false);
    let row = |id: &str, kind: &str, created: i64| json!({"id": id, "type": kind, "text": "x", "time": {"created": created}});
    let mut notice = row("msg_3", "synthetic", 2100);
    notice["metadata"] = json!({"notice": "restart"});
    chat.reads("message", json!([row("msg_4", "user", 2200), notice, row("msg_1", "user", 1500), row("msg_0", "idle", 10)]));
    chat.busy(1500, true);
    chat.played.now = 3000;
    chat.played.up("1");
    let settled =
        chat.played.events.iter().rev().find_map(|e| if let ChatEvent::PromptSettled { uuid, .. } = e { Some(uuid.clone()) } else { None });
    let expected = claude_code_manager_core::store::opencode::ids::message_uuid("msg_4").to_string();
    assert_eq!(settled, Some(expected));
}

/// A chat with the prompt `p1`, a `/compact`, in the turn that runs, and its message.
fn compacting() -> (Chat, String) {
    let mut chat = Chat::new(spec(true));
    chat.prompt("p1", "/compact");
    let message = chat.played.calls.last().and_then(|c| c.body.as_ref()?["id"].as_str().map(str::to_owned)).unwrap();
    chat.event("inbox.enqueued", json!({"inboxID": message, "item": {"type": "compaction", "payload": {}}}));
    chat.event("execution.started", json!({}));
    chat.event("inbox.delivered", json!({"inboxID": message}));
    chat.skip();
    (chat, message)
}

fn compaction_fails(chat: &mut Chat, message: &str, reason: &str, kind: &str) {
    chat.event("compaction.failed", json!({"reason": reason, "inputID": message, "error": {"type": kind, "message": "too long"}}));
}

#[test]
fn a_compaction_that_was_all_there_was_to_its_turn_fails_it() {
    let failed = |reason: &str, kind: &str| {
        let (mut chat, message) = compacting();
        compaction_fails(&mut chat, &message, reason, kind);
        chat.event("execution.succeeded", json!({}));
        chat.told()
    };
    let fine = ["end true", "p1 Completed", "idle"];
    assert_eq!(failed("manual", "provider.invalid-request"), ["failure too long", "end false", "p1 Completed", "idle"]);
    assert_eq!(failed("manual", "aborted"), fine, "a Stop is told of as one");
    assert_eq!(failed("auto", "provider.invalid-request"), fine, "the turn itself says how that ended");
}

#[test]
fn a_compaction_that_fails_in_a_turn_which_does_more_leaves_the_turn_as_it_ended() {
    let ended = |chat: &mut Chat| {
        chat.skip();
        chat.event("execution.succeeded", json!({}));
        chat.told()
    };
    let not_compacted = "The conversation was not compacted: too long";
    let (mut chat, message) = compacting();
    compaction_fails(&mut chat, &message, "manual", "compaction.failed");
    chat.send("p2");
    chat.arrives("p2");
    chat.taken("p2");
    chat.event("step.started", json!({"assistantMessageID": "msg_a", "model": {"providerID": "stub", "id": "m"}}));
    assert_eq!(ended(&mut chat), [not_compacted, "end true", "p1 Completed", "p2 Completed", "idle"]);
    let mut chat = Chat::running(spec(true));
    compaction_fails(&mut chat, "msg_of_a_terminal", "manual", "compaction.failed");
    assert_eq!(ended(&mut chat), ["end true", "p1 Completed", "idle"], "a terminal reads of its own");
}

#[test]
fn a_compaction_that_failed_unheard_fails_its_turn_too() {
    let (mut chat, message) = compacting();
    chat.played.down(false);
    let now = chat.played.now;
    let row = json!({"id": message, "type": "compaction", "status": "failed", "reason": "manual", "error": {"type": "compaction.failed", "message": "too long"}, "time": {"created": now}});
    chat.reads(
        "message",
        json!([{"id": id("msg", now + 5, 0), "type": "idle", "outcome": "succeeded", "time": {"created": now + 5}}, row]),
    );
    chat.skip();
    chat.played.up("1");
    assert_eq!(chat.told(), ["failure too long", "end false", "p1 Completed", "idle"]);
}

#[test]
fn a_service_on_its_way_up_or_down_has_not_answered() {
    let mut chat = Chat::new(spec(true));
    chat.send("p1");
    chat.answer("/prompt", 503, json!({"message": "starting"}));
    assert_eq!(chat.told(), Vec::<String>::new());
    chat.tick();
    assert_eq!(chat.did(), ["post p1", "post p1"]);
}

#[test]
fn a_read_from_before_the_last_end_stands_in_no_prompts_way() {
    let mut chat = Chat::running(spec(true));
    chat.played.asleep = Some(Vec::new());
    chat.busy(chat.played.now - 1, false);
    chat.event("execution.succeeded", json!({}));
    chat.skip();
    chat.send("p2");
    chat.played.wake();
    assert_eq!(chat.did(), ["post p2"]);
}

#[test]
fn a_turn_over_in_the_millisecond_it_began_in_stands_in_no_prompts_way() {
    let mut chat = Chat::new(spec(true));
    let tied = json!({"data": {"id": SES, "time": {"created": 1, "busy": 1010, "idle": 1010}}});
    chat.played.reads.insert("/api/session/*".into(), tied);
    chat.played.now = 61_010;
    chat.send("p1");
    assert_eq!((chat.did(), chat.count("/session/active")), (vec!["post p1".to_owned()], 0));
}

#[test]
fn a_turn_begun_in_the_millisecond_the_last_ended_in_is_known_by_what_it_took() {
    let mut chat = Chat::new(spec(true));
    chat.played.now = 2000;
    let tied = json!({"data": {"id": SES, "time": {"created": 1, "busy": 1010, "idle": 1010}}});
    chat.played.reads.insert("/api/session/*".into(), tied);
    chat.played.reads.insert("/api/session/active".into(), json!({"data": {SES: {"type": "running"}}}));
    let end = json!({"id": id("msg", 1010, 0), "type": "idle", "outcome": "succeeded", "time": {"created": 1010}});
    chat.reads("message", json!([end.clone()]));
    chat.played.down(false);
    chat.played.up("1");
    assert!(!chat.played.wire.in_turn(), "that was the last");
    chat.reads("message", json!([{"id": id("msg", 1012, 0), "type": "user", "time": {"created": 1012}}, end]));
    chat.played.down(false);
    chat.played.up("1");
    assert!(chat.played.wire.in_turn());
}

/// Its turn fails before it takes anything, and the service starts no other for what it failed over.
#[test]
fn a_prompt_whose_turn_failed_before_it_took_it_comes_back_with_why() {
    let error = json!({"type": "unknown", "message": "Agent not found: \"nope\""});
    let given_back = |chat: &mut Chat| {
        chat.holds(&["p1"]);
        chat.tick();
        chat.did();
        chat.event("inbox.cancelled", json!({"inboxID": chat.message("p1")}));
        chat.told()
    };
    let mut chat = Chat::new(spec(true));
    chat.send("p1");
    chat.answer("/prompt", 200, Value::Null);
    chat.arrives("p1");
    chat.event("execution.started", json!({}));
    chat.event_at(chat.played.now, "execution.failed", json!({"error": error}));
    assert_eq!(chat.told(), ["running", "failure Agent not found: \"nope\"", "p1 Sending", "end false"]);
    assert_eq!(given_back(&mut chat), ["p1 Cancelled", "idle"], "the failure was told");
    let mut chat = Chat::new(spec(true));
    chat.send("p1");
    chat.answer("/prompt", 200, Value::Null);
    chat.arrives("p1");
    chat.played.down(false);
    let now = chat.played.now + 1;
    chat.reads(
        "message",
        json!([{"id": id("msg", now, 0), "type": "idle", "outcome": "failed", "error": error, "time": {"created": now}}]),
    );
    chat.holds(&["p1"]);
    chat.played.now = now;
    chat.played.up("1");
    chat.skip();
    assert_eq!(given_back(&mut chat), ["p1 Cancelled", "Agent not found: \"nope\"", "idle"], "nobody heard of the turn");
}

#[test]
fn nobody_is_asked_for_a_prompt_that_was_stopped() {
    let mut chat = Chat::new(spec(true));
    chat.played.asleep = Some(Vec::new());
    chat.busy(1500, false);
    chat.send("p1");
    chat.stop();
    chat.played.wake();
    assert_eq!(chat.count("/session/active"), 0);
    assert_eq!(chat.told(), ["end interrupted", "p1 Cancelled", "idle"]);
}

/// A chat whose `/compact` became the one another client's `/compact` made already.
fn theirs() -> Chat {
    let mut chat = Chat::new(spec(true));
    let item = json!({"inboxID": "msg_other", "item": {"type": "compaction", "payload": {}}});
    chat.prompt("p1", "/compact");
    chat.event("inbox.enqueued", item);
    chat.answer("/compact", 200, json!({"data": {"id": "msg_other"}}));
    chat.skip();
    chat
}

#[test]
fn another_clients_compaction_stays_its_own_though_ours_is_the_same() {
    let mut chat = theirs();
    chat.event("execution.started", json!({}));
    chat.event("inbox.delivered", json!({"inboxID": "msg_other"}));
    chat.skip();
    chat.asks(1, SES);
    assert_eq!((chat.did(), chat.told()), (Vec::new(), vec!["card per 1".to_owned(), "RequiresAction".into()]));
    let mut chat = theirs();
    chat.stop();
    assert_eq!(
        (chat.did(), chat.told()),
        (vec!["interrupt".to_owned()], vec!["end interrupted".to_owned(), "p1 Cancelled".into(), "idle".into()])
    );
    let mut chat = theirs();
    chat.reads("inbox", json!([{"id": "msg_other", "type": "compaction", "payload": {}}]));
    chat.tick();
    let parked = "Another OpenCode window stopped this before it started.";
    assert_eq!((chat.did(), chat.told()), (Vec::new(), vec!["p1 Cancelled".to_owned(), parked.into(), "idle".into()]));
}

#[test]
fn a_second_compaction_of_ours_that_became_the_first_is_ours() {
    let mut chat = Chat::new(spec(true));
    chat.prompt("p1", "/compact");
    let own = chat.played.calls.last().unwrap().body.as_ref().unwrap()["id"].clone();
    chat.event("inbox.enqueued", json!({"inboxID": own, "item": {"type": "compaction", "payload": {}}}));
    chat.prompt("p2", "/compact");
    chat.answer("/compact", 200, json!({"data": {"id": own}}));
    chat.event("execution.started", json!({}));
    chat.event("inbox.delivered", json!({"inboxID": own}));
    chat.skip();
    chat.asks(1, SES);
    assert_eq!(chat.did(), ["reply per 1"]);
}

#[test]
fn a_prompt_said_again_goes_as_any_does() {
    let mut chat = Chat::running(spec(true));
    chat.send("p2");
    chat.answer("/prompt", 0, Value::Null);
    chat.tick();
    assert_eq!(chat.did(), ["post p2", "post p2"], "into the turn that runs, at once");
}

#[test]
fn a_commands_prompt_is_found_in_the_inbox_and_is_no_other_commands() {
    let mut chat = Chat::new(spec(true));
    chat.prompt("p1", "/hello you");
    chat.prompt("p2", "/hello me");
    let item = |id: &str| json!({"id": id, "type": "user", "payload": {"text": "x"}, "time": {"created": 1005}});
    chat.reads("inbox", json!([item("msg_1")]));
    chat.played.down(false);
    chat.played.up("1");
    let settled = |chat: &Chat| chat.played.events.iter().filter(|e| matches!(e, ChatEvent::PromptSettled { .. })).count();
    assert_eq!(settled(&chat), 1);
    chat.event("execution.started", json!({}));
    chat.event("inbox.delivered", json!({"inboxID": "msg_1"}));
    chat.reads("inbox", json!([]));
    chat.reads("message", json!([{"id": "msg_1", "type": "user", "time": {"created": 1005}}]));
    let before = settled(&chat);
    chat.played.down(false);
    chat.played.up("1");
    assert_eq!(settled(&chat), before, "the second made none so far");
}
