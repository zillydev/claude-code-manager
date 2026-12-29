//! A Stop, a stopped service and a closing chat, each step in the order that matters.

use std::collections::BTreeMap;

use ccm_core::driver::DriverSpec;
use ccm_core::http::Method;
use ccm_core::wire::Wire;
use ccm_domain::backend::chat::{ChatEvent, PromptId};
use serde_json::{Value, json};

use super::super::played::Played;
use super::super::rig::spec;
use super::{Chat, FOLDER, SES, id};

#[test]
fn a_turn_of_a_service_that_goes_down_is_paused_and_keeps_its_count() {
    let mut chat = Chat::running(spec(true));
    chat.event("step.ended", json!({"assistantMessageID": "msg_a", "finish": "tool-calls", "tokens": {"output": 5, "reasoning": 2}}));
    let activity = |chat: &Chat| {
        let last =
            chat.played.events.iter().rev().find_map(|e| if let ChatEvent::Activity { activity } = e { Some(activity) } else { None });
        last.map(|a| (a.label.clone().unwrap_or_default(), a.retry_cause.clone(), a.tokens)).unwrap()
    };
    assert_eq!(activity(&chat), ("requesting".into(), None, Some(7)), "its calls ran, so the model is asked again");
    chat.event("execution.interrupted", json!({"reason": "shutdown"}));
    assert_eq!(activity(&chat), ("retrying".into(), Some("service_restarting".into()), Some(7)));
    assert_eq!(chat.told(), Vec::<String>::new());
    assert!(chat.played.wire.in_turn());
}

/// A chat whose turn was stopped while the service was stopped, with the prompt `p2` behind it, once the service runs
/// again and has the turn open.
pub(super) fn owing() -> Chat {
    let mut chat = Chat::running(spec(true));
    let busy = chat.played.now;
    chat.played.down(true);
    chat.stop();
    assert_eq!(chat.told(), ["end interrupted", "p1 Completed", "idle"], "nothing runs, so it settles at once");
    chat.send("p2");
    chat.played.now += 1000;
    chat.busy(busy, true);
    chat.played.up("2");
    assert_eq!(chat.did(), ["environment", "interrupt"], "the prompt waits, or it would be stopped with the turn");
    chat
}

#[test]
fn a_turn_the_service_resumes_after_its_stop_is_stopped_as_it_goes_on_and_no_other() {
    let mut chat = owing();
    chat.answer("/interrupt", 200, json!({"interrupted": false}));
    chat.event("execution.started", json!({}));
    assert_eq!(chat.did(), ["interrupt"]);
    chat.answer("/interrupt", 200, json!({"interrupted": true}));
    chat.tick();
    assert_eq!(chat.did(), Vec::<String>::new(), "one that was answered well needs no second");
    chat.event("execution.interrupted", json!({"reason": "user"}));
    assert_eq!((chat.did(), chat.told()), (vec!["post p2".to_owned()], Vec::<String>::new()));
    chat.event("execution.started", json!({}));
    assert_eq!((chat.did(), chat.told()), (Vec::new(), vec!["running".to_owned()]), "the next turn is no turn to stop");
}

#[test]
fn a_turn_nobody_resumes_is_waited_for_a_second() {
    let mut chat = owing();
    chat.answer("/interrupt", 0, Value::Null);
    assert_eq!((chat.tick(), chat.did()), (1000, vec!["interrupt".to_owned()]), "the first was lost");
    chat.answer("/interrupt", 200, json!({"interrupted": false}));
    chat.tick();
    assert_eq!(chat.did(), ["post p2"]);
}

#[test]
fn a_turn_that_goes_on_is_stopped_however_its_interrupts_are_answered() {
    let mut chat = owing();
    chat.answer("/interrupt", 200, json!({"interrupted": false}));
    chat.tick();
    let early = chat.played.calls.iter().rfind(|c| c.path.ends_with("/interrupt")).unwrap().id;
    chat.event("execution.started", json!({}));
    assert_eq!(chat.did(), ["interrupt", "interrupt"], "after a second, and as it went on");
    chat.played.reply(early, 200, json!({"interrupted": false}));
    chat.answer("/interrupt", 0, Value::Null);
    chat.tick();
    assert_eq!(chat.did(), ["interrupt"], "that one was lost, and the first came too early");
}

#[test]
fn a_stop_leaves_the_turn_another_client_started_meanwhile() {
    let mut chat = Chat::new(spec(true));
    chat.send("p1");
    chat.played.down(false);
    chat.answer("/prompt", 0, Value::Null);
    chat.stop();
    chat.busy(1500, true);
    let item = chat.item("p1");
    chat.reads("inbox", json!([{"id": chat.message("p1"), "type": "user", "payload": item["payload"], "time": {"created": 1000}}]));
    chat.played.now = 2000;
    chat.played.up("1");
    assert_eq!(chat.did(), ["post p1", "withdraw p1"]);
    chat.answer(&format!("/inbox/{}", chat.message("p1")), 200, Value::Null);
    chat.tick();
    assert_eq!(chat.did(), Vec::<String>::new());
    assert!(chat.played.wire.in_turn());
}

#[test]
fn a_lost_interrupt_goes_out_again() {
    let mut chat = Chat::running(spec(true));
    chat.busy(1, true);
    chat.stop();
    chat.answer("/interrupt", 0, Value::Null);
    assert_eq!((chat.did(), chat.tick(), chat.did()), (vec!["interrupt".to_owned()], 1000, vec!["interrupt".to_owned()]));
}

#[test]
fn a_stop_with_nothing_to_stop_ends_no_turn() {
    let mut chat = Chat::new(spec(true));
    chat.stop();
    assert_eq!((chat.told(), chat.did()), (vec!["idle".to_owned()], Vec::new()));
}

#[test]
fn what_waits_as_another_window_stops_the_turn_comes_back_at_once_the_newest_first() {
    let mut chat = Chat::running(spec(true));
    for name in ["p2", "p3"] {
        chat.send(name);
        chat.answer("/prompt", 200, Value::Null);
        chat.arrives(name);
    }
    chat.skip();
    chat.event("execution.interrupted", json!({"reason": "user"}));
    assert_eq!(chat.did(), ["withdraw p3", "withdraw p2"]);
    assert_eq!(chat.told(), ["p2 Sending", "p3 Sending", "end interrupted", "p1 Completed"]);
    chat.holds(&["p2", "p3"]);
    for name in ["p3", "p2"] {
        chat.answer(&format!("/inbox/{}", chat.message(name)), 204, Value::Null);
    }
    chat.tick();
    assert_eq!(chat.did(), Vec::<String>::new(), "each was taken back already");
    for name in ["p3", "p2"] {
        chat.event("inbox.cancelled", json!({"inboxID": chat.message(name)}));
    }
    let parked = "Another OpenCode window stopped this before it started.";
    assert_eq!(chat.told(), ["p3 Cancelled", "p2 Cancelled", parked, "idle"], "one notice for both");
}

#[test]
fn a_stop_gives_back_what_the_service_had_before_what_it_never_got() {
    let mut chat = Chat::running(spec(true));
    chat.send("p2");
    chat.arrives("p2");
    chat.holds(&["p2"]);
    chat.stop();
    chat.send("p3");
    chat.stop();
    chat.skip();
    chat.event("inbox.cancelled", json!({"inboxID": chat.message("p2")}));
    chat.event("execution.interrupted", json!({"reason": "user"}));
    assert_eq!(chat.told(), ["end interrupted", "p2 Cancelled", "p3 Cancelled", "p1 Completed", "idle"]);
}

#[test]
fn a_prompt_from_the_box_again_is_not_answered_as_well() {
    let payload = json!({"text": "x", "metadata": {"ccm": {"prompt": "p9"}}});
    let inbox = json!({"data": [{"id": "msg_9", "type": "user", "payload": payload}]});
    let back = || DriverSpec { returned: vec![PromptId("p9".into())], ..spec(true) };
    let played = || Played::with(SES, FOLDER, back(), BTreeMap::from([("/api/session/*/inbox".to_owned(), inbox.clone())]));
    assert!(played().calls.iter().any(|c| c.method == Method::Delete && c.path.ends_with("/inbox/msg_9")));
    assert_eq!(played().wire.returned_unsettled(), [PromptId("p9".into())]);
    let settled = Played::with(SES, FOLDER, back(), BTreeMap::new());
    assert_eq!(settled.wire.returned_unsettled(), [], "the service has nothing of it any more");
    // One that a turn takes all the same stops it, unless another client is in it too.
    for shared in [false, true] {
        let mut chat = Chat { played: played(), events: 0, done: (0, 0) };
        chat.played.now = 1000;
        chat.event("execution.started", json!({}));
        if shared {
            chat.foreign();
        }
        chat.skip();
        chat.event("inbox.delivered", json!({"inboxID": "msg_9"}));
        assert_eq!(chat.did().contains(&"interrupt".to_owned()), !shared);
    }
}

#[test]
fn what_waits_beside_a_prompt_from_the_box_again_goes_back_with_its_turn() {
    let payload = json!({"text": "x", "metadata": {"ccm": {"prompt": "p9"}}});
    let inbox = json!({"data": [{"id": "msg_9", "type": "user", "payload": payload}]});
    let back = DriverSpec { returned: vec![PromptId("p9".into())], ..spec(true) };
    let played = Played::with(SES, FOLDER, back, BTreeMap::from([("/api/session/*/inbox".to_owned(), inbox)]));
    let mut chat = Chat { played, events: 0, done: (0, 0) };
    chat.played.now = 1000;
    chat.send("p1");
    chat.answer("/prompt", 200, Value::Null);
    chat.arrives("p1");
    chat.skip();
    chat.event("execution.started", json!({}));
    chat.event("inbox.delivered", json!({"inboxID": "msg_9"}));
    assert_eq!(chat.did(), ["withdraw p1", "interrupt"], "nobody starts a turn for it after a Stop");
    chat.event("inbox.cancelled", json!({"inboxID": chat.message("p1")}));
    chat.event("execution.interrupted", json!({"reason": "user"}));
    assert_eq!(chat.told(), ["running", "end interrupted", "p1 Cancelled", "idle"]);
}

#[test]
fn a_compaction_from_the_box_again_is_stopped_though_nobody_signs_it() {
    let mut chat = Chat::new(spec(true));
    chat.prompt("p1", "/compact");
    let message = chat.played.calls.last().and_then(|c| c.body.as_ref()?["id"].as_str().map(str::to_owned)).unwrap();
    chat.event("inbox.enqueued", json!({"inboxID": message, "item": {"type": "compaction", "payload": {}}}));
    chat.played.down(true);
    chat.stop();
    chat.reads("inbox", json!([{"id": message, "type": "compaction", "payload": {}}]));
    chat.played.up("2");
    chat.event("execution.started", json!({}));
    chat.skip();
    chat.event("inbox.delivered", json!({"inboxID": message}));
    assert_eq!(chat.did(), ["interrupt"]);
}

#[test]
fn a_closing_chat_takes_back_what_waits_in_anothers_turn_and_waits_to_know_whose_one_is() {
    let mut chat = Chat::new(spec(true));
    chat.event("execution.started", json!({}));
    chat.foreign();
    chat.send("p1");
    chat.arrives("p1");
    chat.skip();
    chat.close();
    assert_eq!(chat.did(), ["withdraw p1"]);
    let mut chat = Chat::new(spec(true));
    chat.event("execution.started", json!({}));
    chat.close();
    assert!(!chat.played.wire.closed_clean(), "it may be a prompt's of ours");
    chat.foreign();
    assert!(chat.played.wire.closed_clean());
}

#[test]
fn a_prompt_that_a_turn_took_as_the_user_stopped_it_is_stopped_with_the_turn() {
    let mut chat = Chat::new(spec(true));
    chat.send("p1");
    chat.answer("/prompt", 200, Value::Null);
    chat.arrives("p1");
    chat.played.asleep = Some(Vec::new());
    chat.stop();
    chat.event("execution.started", json!({}));
    chat.taken("p1");
    assert_eq!(chat.did(), ["post p1", "withdraw p1", "interrupt"]);
    chat.answer(&format!("/inbox/{}", chat.message("p1")), 204, Value::Null);
    chat.answer("/interrupt", 200, json!({"interrupted": false}));
    chat.played.wake();
    assert_eq!(chat.did(), ["interrupt"], "the first came before the turn");
}

#[test]
fn a_stop_the_service_is_stopped_over_settles_at_once() {
    let mut chat = Chat::running(spec(true));
    chat.busy(chat.played.now, true);
    chat.stop();
    chat.skip();
    chat.played.down(true);
    assert_eq!(chat.told(), ["end interrupted", "p1 Completed", "idle"]);
}

#[test]
fn a_look_that_lost_a_read_leaves_nothing_to_the_next() {
    // The first look's other answers are of another moment than the second's, and may be lost as well.
    for status in [0, 200] {
        let mut chat = Chat::running(spec(true));
        chat.played.asleep = Some(Vec::new());
        chat.stop();
        chat.answer("/interrupt", 200, json!({"interrupted": true}));
        let first: Vec<u64> = chat.played.asleep.take().unwrap().iter().map(|c| c.id).collect();
        chat.played.reply(first[0], 0, Value::Null);
        chat.played.asleep = Some(Vec::new());
        chat.tick();
        chat.played.reply(first[1], 200, json!({"data": []}));
        chat.played.reply(first[2], status, json!({"data": {}}));
        chat.skip();
        let now = chat.played.now;
        chat.reads("message", json!([{"id": id("msg", now, 9), "type": "idle", "outcome": "interrupted", "time": {"created": now}}]));
        chat.played.wake();
        assert_eq!(chat.told(), ["end interrupted", "p1 Completed", "idle"], "answered {status}");
    }
}

#[test]
fn a_prompt_lost_with_the_stream_and_let_go_since_is_not_posted_again() {
    for closes in [false, true] {
        let mut chat = Chat::new(spec(true));
        chat.send("p1");
        chat.played.down(false);
        chat.answer("/prompt", 0, Value::Null);
        if closes {
            chat.close()
        } else {
            chat.stop()
        }
        chat.played.up("1");
        assert_eq!(chat.did().iter().filter(|d| *d == "post p1").count(), 1, "closes: {closes}");
        assert!(chat.told().contains(&"p1 Cancelled".to_owned()));
    }
}

#[test]
fn a_chat_that_closes_while_the_stream_is_down_leaves_once_it_is_back() {
    let mut chat = Chat::new(spec(true));
    chat.event("execution.started", json!({}));
    chat.foreign();
    chat.send("p1");
    chat.answer("/prompt", 200, Value::Null);
    chat.arrives("p1");
    chat.played.down(false);
    chat.send("p2");
    chat.close();
    chat.skip();
    chat.holds(&["p1"]);
    chat.played.up("1");
    assert_eq!(chat.did(), ["withdraw p1"], "and what waited for the stream never goes out");
}

#[test]
fn a_chat_that_closes_before_its_prompt_went_out_sends_it_no_more() {
    let mut chat = Chat::new(spec(true));
    chat.played.asleep = Some(Vec::new());
    chat.send("p1");
    chat.close();
    chat.played.wake();
    assert_eq!(chat.did(), Vec::<String>::new());
    assert!(chat.played.wire.closed_clean());
}

#[test]
fn a_turn_that_ended_before_its_stop_could_be_carried_out_is_left() {
    let mut chat = Chat::running(spec(true));
    let began = chat.played.now;
    chat.played.down(true);
    chat.stop();
    chat.send("p2");
    chat.skip();
    // The session was read after the turn's end, the messages just before it.
    chat.played.reads.insert("/api/session/*".into(), json!({"data": {"id": SES, "time": {"created": 1, "busy": began, "idle": 1990}}}));
    chat.played.now = 2000;
    chat.played.up("2");
    assert_eq!(chat.did(), ["environment"], "an interrupt would stop whatever runs next");
    chat.reads("message", json!([{"id": id("msg", 1990, 0), "type": "idle", "outcome": "succeeded", "time": {"created": 1990}}]));
    chat.tick();
    assert_eq!(chat.did(), ["post p2"]);
}
