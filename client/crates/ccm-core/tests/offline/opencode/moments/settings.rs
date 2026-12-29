//! The folder's lists and the session's settings and rules, as they change under a chat.

use std::collections::BTreeMap;

use ccm_core::driver::DriverInput;
use ccm_core::http::Method;
use ccm_domain::backend::chat::{ChatEvent, ChatInfo};
use serde_json::{Value, json};

use super::super::played::Played;
use super::super::rig::spec;
use super::{Chat, FOLDER, SES};

fn info(chat: &Chat) -> ChatInfo {
    chat.played.events.iter().rev().find_map(|e| if let ChatEvent::Info { info } = e { Some(info.clone()) } else { None }).unwrap()
}

fn patches(chat: &Chat) -> Vec<Value> {
    let patches = chat.played.calls[chat.done.0..].iter().filter(|c| c.method == Method::Patch);
    patches.filter_map(|c| c.body.as_ref().map(|b| b["permissions"].clone())).collect()
}

#[test]
fn a_list_of_rules_somebody_else_set_meanwhile_is_left() {
    let rules = |chat: &mut Chat, theirs: Option<Value>| {
        chat.event("agent.selected", json!({"agent": "build"}));
        chat.skip();
        if let Some(theirs) = theirs {
            chat.event("permissions", json!({"permissions": theirs}));
        }
        let agents = json!({"location": {"directory": FOLDER}, "data": [{"id": "build", "mode": "primary", "permissions": [
            {"action": "*", "resource": "*", "effect": "allow"}, {"action": "shell", "resource": "rm *", "effect": "deny"}]}]});
        chat.played.lists.insert("/api/agent".into(), agents);
        chat.event("agent.updated", json!({}));
        chat.event("agent.updated", json!({}));
        chat.played.calls[chat.done.0..].iter().filter(|c| c.method == Method::Patch).count()
    };
    assert_eq!(rules(&mut Chat::new(spec(false)), None), 1, "the agent's rules changed, once");
    let theirs = json!([{"action": "shell", "resource": "*", "effect": "allow"}]);
    assert_eq!(rules(&mut Chat::new(spec(false)), Some(theirs)), 0);
    // The rules that were just put on come off again though the service did not say yet that it has them.
    let mut chat = Chat::new(spec(false));
    chat.close();
    let last = chat.played.calls.iter().rfind(|c| c.method == Method::Patch).unwrap();
    assert_eq!(last.body, Some(json!({"permissions": []})));
}

#[test]
fn rules_that_were_lost_with_a_stream_are_put_on_again() {
    let mut chat = Chat::new(spec(false));
    chat.played.down(false);
    chat.skip();
    chat.played.up("1");
    assert_eq!(chat.played.calls[chat.done.0..].iter().filter(|c| c.method == Method::Patch).count(), 1);
}

#[test]
fn another_agents_own_rules_come_with_it() {
    let mut chat = Chat::new(spec(false));
    let agent = |id: &str, denied: &str| {
        let rules = json!([{"action": "*", "resource": "*", "effect": "allow"}, {"action": "shell", "resource": denied, "effect": "deny"}]);
        json!({"id": id, "mode": "primary", "permissions": rules})
    };
    chat.played
        .lists
        .insert("/api/agent".into(), json!({"location": {"directory": FOLDER}, "data": [agent("build", "rm *"), agent("plan", "mv *")]}));
    chat.event("agent.updated", json!({}));
    chat.event("agent.selected", json!({"agent": "build"}));
    chat.skip();
    chat.event("agent.selected", json!({"agent": "plan"}));
    let told = patches(&chat);
    assert_eq!((told.len(), &told[0][3]["resource"]), (1, &json!("mv *")));
}

#[test]
fn a_list_is_read_again_once_for_all_its_changes_and_told_of_if_it_differs() {
    // Opened by a link: the service names the folder by its real path.
    let mut chat = Chat { played: Played::with(SES, "/link", spec(true), BTreeMap::new()), events: 0, done: (0, 0) };
    let told = |chat: &Chat| chat.played.events.iter().filter(|e| matches!(e, ChatEvent::Info { .. })).count();
    let (reads, infos) = (chat.count("/api/agent"), told(&chat));
    chat.played.asleep = Some(Vec::new());
    chat.event("agent.updated", json!({}));
    chat.event("agent.updated", json!({}));
    assert_eq!(chat.count("/api/agent"), reads + 1);
    chat.played.wake();
    assert_eq!(told(&chat), infos, "nothing differs");
    chat.played.lists.insert("/api/agent".into(), json!({"data": [{"id": "solo", "mode": "primary"}]}));
    chat.event("agent.updated", json!({}));
    assert_eq!((told(&chat), info(&chat).modes), (infos + 1, vec!["solo".to_owned()]));
}

#[test]
fn a_model_the_service_refused_can_be_asked_for_again() {
    let mut chat = Chat::new(spec(true));
    let model = info(&chat).models.last().unwrap().id.clone();
    for _ in 0..2 {
        chat.input(DriverInput::SetModel { model: Some(model.clone()) });
        chat.answer("/model", 400, json!({"message": "Model unavailable"}));
        assert_eq!((chat.did(), chat.told()), (vec!["model".to_owned()], vec!["Model unavailable".to_owned()]));
    }
}

#[test]
fn a_title_is_told_of_when_it_changes() {
    let mut chat = Chat::new(spec(true));
    for title in ["New", "New", " ", "Newer"] {
        chat.event("renamed", json!({"title": title}));
    }
    assert_eq!(chat.told(), ["named New", "named Newer"]);
}
