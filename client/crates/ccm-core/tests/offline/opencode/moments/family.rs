//! Subagents and background jobs: whose they are, what they ask, and what a closing chat ends.

use ccm_core::wire::Wire;
use ccm_domain::backend::chat::ChatEvent;
use claude_code_manager_core::store::opencode::ids::part_uuid;
use serde_json::{Value, json};

use super::super::rig::spec;
use super::{Chat, SES, form, id, permission, request};

const CHILD: &str = "ses_child";

fn cancelled(chat: &mut Chat) -> Vec<String> {
    chat.did();
    chat.close();
    let jobs =
        chat.did().into_iter().filter_map(|d| d.strip_prefix("api/experimental/job/")?.split_once("/cancel").map(|(id, _)| id.to_owned()));
    jobs.collect()
}

#[test]
fn a_closing_chat_ends_the_jobs_of_its_own_turns_and_waits_for_their_end() {
    let mut chat = Chat::running(spec(true));
    chat.starts("call_1", "sh_1");
    chat.job("sh_1", SES, "running");
    chat.event("execution.succeeded", json!({}));
    chat.event("execution.started", json!({}));
    chat.foreign();
    chat.starts("call_2", "sh_2");
    chat.job("sh_2", SES, "running");
    chat.event("execution.succeeded", json!({}));
    assert_eq!(cancelled(&mut chat), ["sh_1"], "the other is a terminal's");
    chat.answer("/api/experimental/job/sh_1/cancel?quiet=true", 200, Value::Null);
    assert!(!chat.played.wire.closed_clean(), "it runs until the service says that it ended");
    chat.job("sh_1", SES, "cancelled");
    assert!(chat.played.wire.closed_clean());
}

#[test]
fn a_job_that_a_turn_still_to_be_stopped_starts_is_whoevers_the_turn_is() {
    for shared in [false, true] {
        let mut chat = super::stops::owing();
        chat.event("execution.started", json!({}));
        if shared {
            chat.foreign();
        }
        chat.starts("call_1", "sh_1");
        chat.job("sh_1", SES, "running");
        chat.event("execution.interrupted", json!({"reason": "user"}));
        assert_eq!(cancelled(&mut chat).is_empty(), shared);
    }
}

#[test]
fn a_subagents_request_is_answered_as_its_starters_turn_would_be() {
    let mut chat = Chat::running(spec(true));
    chat.starts("call_1", CHILD);
    chat.job(CHILD, SES, "running");
    chat.event("created", json!({"sessionID": "ses_grandchild", "parentID": CHILD}));
    chat.skip();
    chat.asks(1, CHILD);
    chat.asks(2, "ses_grandchild");
    assert_eq!(chat.did(), ["reply per 1", "reply per 2"]);
    chat.asks(3, "ses_of_another_chat");
    assert_eq!((chat.did(), chat.told()), (Vec::new(), Vec::new()));
    // Once a terminal's turn told it more too, it is not ccm's alone.
    chat.event("execution.succeeded", json!({}));
    chat.event("execution.started", json!({}));
    chat.foreign();
    chat.starts("call_2", CHILD);
    chat.event("execution.succeeded", json!({}));
    chat.skip();
    chat.asks(4, CHILD);
    assert_eq!((chat.did(), chat.told()), (Vec::new(), vec!["card per 4".to_owned()]), "nothing runs here, so nothing waits");
}

/// `/<name>` of a command file that says `subtask: true`: the service starts a subagent, and no turn.
#[test]
fn a_subagent_that_a_command_of_ours_started_is_ours() {
    let starts = |chat: &mut Chat| {
        chat.event("created", json!({"sessionID": CHILD, "parentID": SES}));
        chat.job(CHILD, SES, "running");
        chat.skip();
        chat.asks(1, CHILD);
        chat.did()
    };
    assert_eq!(starts(&mut Chat::new(spec(true))), Vec::<String>::new(), "a terminal's command did");
    let mut chat = Chat::new(spec(true));
    chat.prompt("p1", "/hello you");
    assert_eq!(starts(&mut chat), ["reply per 1"]);
    chat.answer("/command", 204, Value::Null);
    chat.tick();
    assert_eq!(chat.told(), ["end local", "p1 Completed", "idle"]);
    let result = json!({"type": "synthetic", "payload": {"text": "x", "metadata": {"source": "subagent", "childID": CHILD}}});
    chat.event("inbox.enqueued", json!({"inboxID": "msg_result", "item": result}));
    chat.event("execution.started", json!({}));
    chat.event("inbox.delivered", json!({"inboxID": "msg_result"}));
    chat.skip();
    chat.asks(2, SES);
    assert_eq!(chat.did(), ["reply per 2"], "and so is the turn its result wakes");
    assert_eq!(cancelled(&mut chat), [CHILD]);
    assert!(!chat.played.wire.closed_clean(), "it runs until the service says that it ended");
}

#[test]
fn a_subagent_that_a_command_of_ours_started_unheard_is_ours_too() {
    let mut chat = Chat::new(spec(true));
    chat.prompt("p1", "/hello you");
    chat.played.down(false);
    let at = chat.played.now + 1;
    let info = |id: &str, at: i64| json!({"id": id, "kind": "subagent", "sessionID": SES, "childSessionID": id, "status": "running", "title": "count", "time": {"started": at}});
    chat.played.reads.insert("/api/experimental/job".into(), json!({"data": [info(CHILD, at), info("ses_before", at - 100)]}));
    chat.played.now += 5;
    chat.played.up("1");
    assert_eq!(cancelled(&mut chat), [CHILD], "the other was there before the command");
}

#[test]
fn a_subagent_whose_call_a_terminals_turn_made_is_not_a_commands_of_ours() {
    let mut chat = Chat::new(spec(true));
    chat.event("execution.started", json!({}));
    chat.foreign();
    chat.prompt("p1", "/hello you");
    chat.event("created", json!({"sessionID": CHILD, "parentID": SES}));
    chat.starts("call_1", CHILD);
    chat.job(CHILD, SES, "running");
    chat.skip();
    chat.asks(1, CHILD);
    assert_eq!((chat.did(), chat.told()), (Vec::new(), vec!["card per 1".to_owned(), "RequiresAction".into()]));
}

#[test]
fn a_subagents_cards_name_it_and_go_with_their_call_or_with_it() {
    let mut chat = Chat::new(spec(false));
    chat.job(CHILD, SES, "running");
    chat.skip();
    let ask = |chat: &mut Chat, n: u8| {
        let mut ask = permission(n, chat.played.now, CHILD);
        ask["source"] = json!({"type": "tool", "messageID": "msg_c", "id": format!("call_{n}")});
        chat.event("permission.asked", ask);
    };
    ask(&mut chat, 1);
    ask(&mut chat, 2);
    let at = chat.played.now;
    chat.event("form.created", form(3, at, CHILD));
    assert_eq!(chat.told(), ["card per 1", "card per 2", "card frm 3"]);
    assert_eq!(chat.played.cards[&request("frm", 3, at)].agent.as_deref(), Some(CHILD));
    chat.event("tool.success", json!({"sessionID": CHILD, "assistantMessageID": "msg_c", "id": "call_1"}));
    assert_eq!(chat.told(), ["per 1 gone"]);
    chat.event("deleted", json!({"sessionID": CHILD}));
    assert_eq!(chat.told(), ["per 2 gone", "frm 3 gone"]);
}

#[test]
fn a_subagent_known_only_from_the_list_of_jobs_still_asks() {
    let mut chat = Chat::new(spec(false));
    let info = json!({"id": CHILD, "kind": "subagent", "sessionID": SES, "childSessionID": CHILD, "status": "running", "title": "count"});
    chat.played.reads.insert("/api/experimental/job".into(), json!({"data": [info]}));
    chat.played.down(false);
    chat.played.up("1");
    chat.skip();
    chat.asks(1, CHILD);
    assert_eq!(chat.told(), ["card per 1"]);
}

#[test]
fn only_this_chats_jobs_are_listed_and_only_when_they_change() {
    let mut chat = Chat::new(spec(true));
    chat.job("sh_x", "ses_of_another_chat", "running");
    chat.job("sh_1", SES, "completed");
    assert_eq!((chat.told(), chat.played.wire.due()), (Vec::new(), None), "every ordinary command ends as one");
    chat.job("sh_1", SES, "running");
    chat.job("sh_1", SES, "running");
    chat.job("sh_1", SES, "cancelled");
    assert_eq!(chat.told(), ["jobs sh_1", "jobs "]);
}

/// OpenCode tells the model of a result in a turn of its own, which begins within a millisecond: a chat that said it was
/// idle in between would be taken for one that is done.
#[test]
fn an_ended_job_is_shown_until_the_turn_it_wakes_has_begun() {
    let ended = || {
        let mut chat = Chat::new(spec(true));
        chat.job("sh_1", SES, "running");
        chat.skip();
        chat.job("sh_1", SES, "completed");
        assert_eq!(chat.told(), Vec::<String>::new());
        chat
    };
    let mut chat = ended();
    chat.event("execution.started", json!({}));
    assert_eq!(chat.told(), ["running", "jobs "]);
    assert_eq!(chat.played.wire.due(), None);

    let mut chat = ended();
    assert_eq!((chat.tick(), chat.told()), (1000, vec!["jobs ".to_owned()]), "none began");

    let mut chat = ended();
    chat.job("sh_2", SES, "running");
    assert_eq!(chat.told(), ["jobs sh_2"]);
    assert_eq!(chat.played.wire.due(), None);

    let mut chat = ended();
    chat.played.down(false);
    assert_eq!(chat.told(), ["jobs "], "the timers end with the stream");
}

#[test]
fn a_job_of_a_turn_that_ran_unheard_names_its_call() {
    let mut chat = Chat::new(spec(true));
    chat.played.down(false);
    let info = json!({"id": "sh_1", "kind": "shell", "sessionID": SES, "status": "running", "title": "sleep"});
    chat.played.reads.insert("/api/experimental/job".into(), json!({"data": [info]}));
    let call = json!({"type": "tool", "id": "call_1", "name": "shell", "state": {"status": "completed", "metadata": {"shellID": "sh_1"}}});
    let row =
        |n: i64, kind: &str| json!({"id": id("msg", 1000 + n, 0), "type": kind, "time": {"created": 1000 + n, "completed": 1000 + n}});
    let mut reply = row(1, "assistant");
    reply["content"] = json!([{"type": "text", "text": "so"}, call]);
    chat.reads("message", json!([row(2, "idle"), reply.clone(), row(0, "user")]));
    chat.played.up("1");
    let tasks =
        chat.played.events.iter().rev().find_map(|e| if let ChatEvent::BackgroundTasks { tasks } = e { Some(tasks.clone()) } else { None });
    let call = part_uuid(reply["id"].as_str().unwrap(), 1).to_string();
    assert_eq!(tasks.unwrap()[0].tool_use_id, Some(call), "by its place behind the text");
}
