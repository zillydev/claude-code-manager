//! What is asked of the user and what ccm answers by itself.

use ccm_core::driver::DriverInput;
use ccm_core::http::Method;
use ccm_core::wire::Wire;
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody};
use serde_json::{Value, json};

use super::super::rig::spec;
use super::{Chat, FOLDER, SES, form, permission};

#[test]
fn a_request_of_the_last_turn_is_no_card_in_this_one() {
    let mut chat = Chat::running(spec(false));
    let first = chat.played.now;
    chat.played.now += 10;
    chat.event("execution.succeeded", json!({}));
    chat.event("execution.started", json!({}));
    chat.skip();
    chat.event_at(first, "permission.asked", permission(1, first, SES));
    chat.event_at(first, "form.created", form(1, first, SES));
    assert_eq!(chat.told(), Vec::<String>::new());
    chat.asks_a_form(2);
    assert_eq!(chat.told(), ["card frm 2", "RequiresAction"]);
}

#[test]
fn ccm_answers_by_itself_only_in_a_turn_known_to_be_its_own() {
    let asked = |chat: &mut Chat| {
        chat.skip();
        chat.asks(1, SES);
        (chat.told().contains(&"card per 1".to_owned()), chat.did())
    };
    let by_itself = (false, vec!["reply per 1".to_owned()]);
    assert_eq!(asked(&mut Chat::running(spec(true))), by_itself);
    assert_eq!(asked(&mut Chat::running(spec(false))), (true, Vec::new()));
    let mut chat = Chat::new(spec(true));
    chat.event("execution.started", json!({}));
    assert_eq!(asked(&mut chat), (true, Vec::new()), "nothing says whose it is");
    let mut chat = Chat::running(spec(true));
    chat.event("inbox.delivered", json!({"inboxID": "msg_never_seen"}));
    assert_eq!(asked(&mut chat), (true, Vec::new()), "an item nobody knows is not ccm's");
    let mut chat = Chat::running(spec(true));
    chat.close();
    assert_eq!(asked(&mut chat), (true, Vec::new()), "nor as the chat closes");
    // What "always" would not have said is not said for the user either.
    for (key, value) in [("save", Value::Null), ("metadata", json!({"required": true}))] {
        let mut chat = Chat::running(spec(true));
        let mut ask = permission(1, chat.played.now, SES);
        ask[key] = value;
        chat.event("permission.asked", ask);
        assert_eq!((chat.did(), chat.told()), (Vec::new(), vec!["card per 1".to_owned(), "RequiresAction".into()]));
    }
}

/// A chat with the cards `per 1` and `per 2`, the first of them answered.
fn answered() -> Chat {
    let mut chat = Chat::running(spec(false));
    chat.asks(1, SES);
    chat.asks(2, SES);
    allow(&mut chat, 1);
    chat.skip();
    chat
}

fn allow(chat: &mut Chat, n: u8) {
    let card = chat.played.cards.values().find(|c| c.id.ends_with(&n.to_string())).cloned().unwrap();
    chat.input(DriverInput::Answer { card, answer: RequestAnswer::Permit { option: "once".into(), reason: None } });
}

#[test]
fn a_turn_runs_on_once_its_last_card_is_answered_and_each_is_answered_once() {
    let mut chat = answered();
    let card = chat.played.cards.values().next().cloned().unwrap();
    let again = DriverInput::Answer { card, answer: RequestAnswer::Permit { option: "reject".into(), reason: None } };
    assert!(chat.played.wire.input(again, chat.played.now).is_err(), "its answer is on its way");
    let id = chat.played.cards.keys().next().cloned().unwrap();
    chat.event("permission.replied", json!({"requestID": id, "reply": "once"}));
    assert_eq!(chat.told(), Vec::<String>::new(), "the answer to ccm's own says whose it was");
    chat.answer(&format!("{id}/reply"), 204, Value::Null);
    assert_eq!(chat.told(), ["per 1 true "], "the other still waits");
    allow(&mut chat, 2);
    chat.answer("/reply", 204, Value::Null);
    assert_eq!(chat.told(), ["per 2 true ", "running"]);
}

#[test]
fn every_answer_hears_back_when_the_service_is_stopped() {
    let late = |n: u8| format!("per {n} false That question was already answered or withdrawn.");
    let mut chat = answered();
    chat.played.down(true);
    assert_eq!(chat.told(), ["per 1 gone".to_owned(), late(1), "per 2 gone".into(), "running".into()], "one on its way");
    let mut chat = answered();
    chat.played.down(false);
    allow(&mut chat, 2);
    chat.skip();
    chat.played.down(true);
    assert_eq!(
        chat.told(),
        [late(2), "per 1 gone".into(), late(1), "per 2 gone".into(), "running".into()],
        "and one that waited for the stream"
    );
}

#[test]
fn what_ccm_could_not_answer_the_user_does() {
    let mut chat = Chat::running(spec(true));
    chat.asks(1, SES);
    chat.answer("/reply", 400, json!({"message": "no"}));
    assert_eq!(chat.told(), ["card per 1"]);
    allow(&mut chat, 1);
    assert_eq!(chat.did(), ["reply per 1", "reply per 1"]);
}

#[test]
fn a_card_goes_with_the_call_it_asked_for() {
    let mut chat = Chat::running(spec(false));
    let mut ask = permission(1, chat.played.now, SES);
    ask["source"] = json!({"type": "tool", "messageID": "msg_a", "id": "call_1"});
    chat.event("permission.asked", ask);
    chat.skip();
    chat.event("tool.failed", json!({"assistantMessageID": "msg_a", "id": "call_1", "error": {"message": "cut"}}));
    assert_eq!(chat.told(), ["per 1 gone", "running"]);
}

#[test]
fn a_turn_being_stopped_asks_nothing_more() {
    let mut chat = Chat::running(spec(false));
    chat.stop();
    chat.skip();
    chat.asks(1, SES);
    chat.asks_a_form(1);
    assert_eq!(chat.told(), Vec::<String>::new());
}

#[test]
fn an_mcp_servers_form_is_shown_in_its_own_folder_and_while_a_turn_runs() {
    let mut chat = Chat::new(spec(false));
    let event = |chat: &mut Chat, directory: &str, n: u8| {
        chat.played.now += 1;
        let created = chat.played.now;
        let event = json!({"id": format!("evt_{:012x}x", created * 4096), "created": created, "type": "form.created", "location": {"directory": directory}, "data": form(n, created, "global")});
        chat.played.event(&event);
        chat.told()
    };
    assert_eq!(event(&mut chat, FOLDER, 1), Vec::<String>::new(), "it may be of any session");
    chat.event("execution.started", json!({}));
    assert_eq!(chat.told(), ["running", "card frm 1", "RequiresAction"]);
    assert_eq!(event(&mut chat, "/elsewhere", 2), Vec::<String>::new());
    assert_eq!(event(&mut chat, FOLDER, 3), ["card frm 3", "RequiresAction"]);
    chat.event("execution.succeeded", json!({}));
    assert_eq!(chat.told()[..2], ["frm 1 gone", "frm 3 gone"]);
}

#[test]
fn a_form_no_card_can_take_is_sent_back_only_from_a_turn_known_to_be_ccms_own() {
    let asks = |chat: &mut Chat, session: &str| {
        let field = json!({"key": "url", "type": "external", "url": "https://x.dev/login"});
        let ask = json!({"id": "frm_1", "sessionID": session, "title": "Sign in", "fields": [field], "metadata": {"message": "Open it"}});
        chat.skip();
        chat.event("form.created", json!({"form": ask}));
        (chat.did(), chat.told())
    };
    let left = (Vec::new(), vec!["card frm 1".to_owned(), "RequiresAction".into()]);
    let (did, told) = asks(&mut Chat::running(spec(true)), SES);
    assert!(did.len() == 1 && did[0].starts_with("form/frm_1?message=This%20client"), "{did:?}");
    assert_eq!(told, Vec::<String>::new());
    let mut shared = Chat::running(spec(true));
    shared.foreign();
    assert_eq!(asks(&mut shared, SES), left, "the terminal can show it");
    let mut chat = Chat::running(spec(true));
    assert_eq!(asks(&mut chat, "global"), left, "it may be of a terminal's session");
    let card = chat.played.cards["frm_1"].clone();
    let RequestBody::Questions { questions } = &card.body else { panic!("{card:?}") };
    assert_eq!(questions[0].header.as_deref(), Some("Sign in"));
    assert!(questions[0].text.starts_with("Open it\nhttps://x.dev/login\nccm cannot show this question."), "{}", questions[0].text);
    let skip = Answer { chosen: vec![questions[0].options[0].value.clone()], typed: None };
    chat.input(DriverInput::Answer {
        card: card.clone(),
        answer: RequestAnswer::Answers { answers: vec![(questions[0].key.clone(), skip)] },
    });
    let sent = chat.played.calls.last().unwrap().clone();
    let path = "/api/session/global/form/frm_1?location[directory]=%2Fsandbox%2Fwork&message=The%20user%20dismissed";
    assert!(sent.method == Method::Delete && sent.path.starts_with(path), "{sent:?}");
}

#[test]
fn an_answer_to_a_card_that_went_meanwhile_is_told_of_as_late_whatever_the_service_says() {
    let mut chat = Chat::running(spec(false));
    chat.asks(1, SES);
    let card = chat.played.cards.values().next().cloned().unwrap();
    chat.input(DriverInput::Answer { card, answer: RequestAnswer::Permit { option: "once".into(), reason: None } });
    chat.skip();
    chat.event("execution.succeeded", json!({}));
    chat.answer("/reply", 400, json!({"message": "no such request"}));
    let told = chat.told();
    assert_eq!(
        (told[0].as_str(), told.last().unwrap().as_str()),
        ("per 1 gone", "per 1 false That question was already answered or withdrawn.")
    );
}
