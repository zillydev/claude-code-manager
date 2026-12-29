//! Every recording the service left: the live items against its rows, its cards, its turns' ends and its jobs.

use std::collections::{BTreeMap, BTreeSet};

use ccm_core::store::{Generating, tool_summary};
use ccm_core::wire::Wire;
use ccm_domain::backend::chat::{BackgroundTaskKind, ChatEvent, PromptStage, RunState};
use ccm_domain::backend::transcript::ToolResult;
use ccm_domain::machines::host::ViewItem;
use serde_json::Value;

use super::played::{Played, fixture, play, play_all, sessions};
use super::rows;

/// Every recording whose rows were kept.
const TRACES: [&str; 19] = [
    "basic",
    "commands",
    "compaction",
    "errors",
    "extras",
    "files",
    "inbox",
    "interrupt",
    "jobs",
    "model-switch",
    "open",
    "permission-required",
    "permissions",
    "questions",
    "real",
    "recipes",
    "shell",
    "subagents",
    "tools",
];

/// Every session of every recording whose rows were kept, as ccm heard it.
fn all() -> Vec<(String, Played)> {
    TRACES.iter().flat_map(|name| play_all(name).into_iter().map(|played| ((*name).to_owned(), played))).collect()
}

fn leftover<'a>(view: &'a [ViewItem<'a>]) -> Vec<&'a ViewItem<'a>> {
    view.iter().filter(|i| !matches!(i, ViewItem::Turn(_))).collect()
}

#[test]
fn every_live_item_leaves_as_the_transcript_draws_it_and_none_is_left_or_drawn_twice() {
    let mut blocks = 0;
    for (name, played) in all() {
        let rows = played.rows(&name);
        let turns = rows::turns(&rows, &played.session, Generating::Leave);
        let running = rows::running(&rows, &played.session, &turns);
        let held: BTreeSet<&str> =
            turns.iter().flat_map(|t| std::iter::once(&t.uuid).chain(&t.uuids)).chain(&running).map(String::as_str).collect();
        let mut calls = BTreeMap::new();
        for event in &played.events {
            match event {
                ChatEvent::Settled { uuid, message_id, index } => {
                    assert!(held.contains(uuid.as_str()), "{name}: block {index} of {message_id} settles on no row");
                    let call = calls.get(&(message_id, index));
                    assert!(call.is_none_or(|id| id == uuid), "{name}: the card of {message_id} {index} is not its row's: {call:?}");
                    blocks += 1;
                }
                ChatEvent::BlockStart { message_id, index, tool_id: Some(id), .. } => drop(calls.insert((message_id, index), id.clone())),
                ChatEvent::ToolOutputDelta { tool_id: id, .. }
                | ChatEvent::ToolDone { tool_id: id, .. }
                | ChatEvent::ToolOutput { result: ToolResult { tool_id: id, .. } } => {
                    assert!(calls.values().any(|call| call == id), "{name}: {id} is no call's");
                }
                ChatEvent::BackgroundTasks { tasks } => {
                    let of = tasks.iter().filter_map(|t| t.tool_use_id.as_deref());
                    of.for_each(|id| assert!(held.contains(id), "{name}: a task of {id}, which is no row's"));
                }
                _ => {}
            }
        }
        let live = played.live();
        let view = live.view(&turns);
        for item in leftover(&view) {
            let runs = |b: &&ccm_domain::machines::host::LiveBlock| b.uuid.as_ref().is_some_and(|u| running.contains(u));
            let still = matches!(item, ViewItem::Reply { blocks, .. } if blocks.iter().all(runs));
            assert!(still, "{name}: {item:#?}");
        }
    }
    assert!(blocks > 300, "{blocks} blocks were compared");
}

/// The database lags behind the stream: only what it holds leaves.
#[test]
fn the_rows_before_a_turn_retire_nothing_of_it() {
    let mut compared = 0;
    for (name, played) in all() {
        let rows = played.rows(&name);
        let own: Vec<&Value> =
            rows.iter().filter(|r| r["table"] == "session_message" && r["session_id"] == played.session.as_str()).collect();
        for (at, _) in own.iter().enumerate().filter(|(_, r)| r["type"] == "user") {
            let message = own[at]["id"].as_str().unwrap();
            let next = own[at + 1..].iter().take_while(|r| r["type"] != "user" && r["type"] != "idle");
            let replies: Vec<&str> = next.filter(|r| r["type"] == "assistant").filter_map(|r| r["id"].as_str()).collect();
            let before = own[at]["seq"].as_i64();
            let kept = rows.iter().filter(|r| r["table"] != "session_message" || r["seq"].as_i64() < before);
            let turns = rows::turns(&kept.cloned().collect::<Vec<_>>(), &played.session, Generating::Leave);
            let whole = played.live();
            let live: Vec<_> = whole.blocks().iter().filter(|b| replies.contains(&b.message_id.as_str())).collect();
            let view = whole.view(&turns);
            let drawn: Vec<_> =
                view.iter().filter_map(|i| if let ViewItem::Reply { blocks, .. } = i { Some(blocks) } else { None }).flatten().collect();
            assert!(live.iter().all(|b| drawn.contains(&b)), "{name}: a block of the turn after {message} left early");
            compared += live.len();
        }
    }
    assert!(compared > 200, "{compared} blocks were compared");
}

/// Each call as a window draws it, by its id.
fn live_calls(events: &[ChatEvent]) -> BTreeMap<String, rows::Drawn> {
    let mut calls = BTreeMap::new();
    let mut places = BTreeMap::new();
    for event in events {
        match event {
            ChatEvent::BlockStart { message_id, index, tool_name: Some(name), tool_id: Some(id), .. } => {
                places.insert((message_id, index), id);
                calls.insert(id.clone(), (name.clone(), tool_summary(name, ""), None));
            }
            ChatEvent::ToolInput { message_id, index, input_json } => {
                let call = calls.get_mut(places[&(message_id, index)]).unwrap();
                call.1 = tool_summary(&call.0, input_json);
            }
            ChatEvent::ToolOutput { result } => calls.get_mut(&result.tool_id).unwrap().2 = Some(result.clone()),
            _ => {}
        }
    }
    calls
}

#[test]
fn a_live_call_is_drawn_as_the_row_it_settles_on() {
    let mut compared = 0;
    for (name, played) in all() {
        let stored = rows::calls(&rows::turns(&played.rows(&name), &played.session, Generating::Draw));
        for (id, call) in live_calls(&played.events) {
            assert_eq!(stored.get(&id), Some(&call), "{name}: {id}");
            compared += 1;
        }
    }
    assert!(compared > 90, "{compared} calls were compared");
}

/// While a turn still runs, a call the database holds is drawn by its row alone.
#[test]
fn a_call_its_row_holds_is_drawn_once_in_mid_turn() {
    let mut compared = 0;
    for (name, played) in all() {
        let rows = played.rows(&name);
        for part in rows.iter().filter(|r| r["type"] == "tool" && r["session_id"] == played.session.as_str()) {
            let id = rows::part_id(part);
            let done = |e: &ChatEvent| matches!(e, ChatEvent::ToolDone { tool_id, .. } if *tool_id == id);
            let Some(done) = played.events.iter().position(done) else { continue };
            let turns = rows::turns(&rows::at_call(&rows, part), &played.session, Generating::Leave);
            assert!(rows::calls(&turns).contains_key(&id), "{name}: the transcript lacks {id}");
            let live = played.fold(done + 1);
            let drawn = live.view(&turns);
            let (message, index) = (part["message_id"].as_str().unwrap(), part["ordinal"].as_u64());
            let own = |b: &&ccm_domain::machines::host::LiveBlock| b.message_id == message && Some(u64::from(b.index)) == index;
            let twice = leftover(&drawn).into_iter().any(|i| matches!(i, ViewItem::Reply { blocks, .. } if blocks.iter().any(own)));
            assert!(!twice, "{name}: {id} is drawn by its row and live");
            compared += 1;
        }
    }
    assert!(compared > 90, "{compared} calls were compared");
}

#[test]
fn a_block_holds_the_text_its_row_does() {
    let mut texts = 0;
    for (name, played) in all() {
        let stored = rows::texts(&played.rows(&name));
        for block in played.live().blocks() {
            let id = (block.message_id.clone(), block.index);
            if let Some(text) = stored.get(&id).filter(|_| block.tool_name.is_none()) {
                assert_eq!(&block.text, text, "{name}: {id:?}");
                texts += 1;
            }
        }
    }
    assert!(texts > 200, "{texts} texts were compared");
}

#[test]
fn each_turn_ends_as_its_idle_row_says_and_every_prompt_it_took_is_answered() {
    for (name, played) in all() {
        let rows = played.rows(&name);
        let idle = rows.iter().filter(|r| r["type"] == "idle" && r["session_id"] == played.session.as_str());
        let stored: Vec<&str> = idle.map(|r| r["data"]["outcome"].as_str().unwrap()).collect();
        let mut open = false;
        let mut told = Vec::new();
        for event in &played.events {
            match event {
                ChatEvent::Run { run: RunState::Running } => open = true,
                // A Stop that found no turn ends none.
                ChatEvent::TurnEnded { ok, interrupted, .. } if std::mem::take(&mut open) => {
                    told.push(if *interrupted {
                        "interrupted"
                    } else if *ok {
                        "succeeded"
                    } else {
                        "failed"
                    });
                }
                _ => {}
            }
        }
        // A compaction the user asked for that failed ends its turn well by the service's word.
        let compactions =
            fixture(&name).iter().any(|r| r["event"]["type"] == "session.compaction.failed" && r["event"]["data"]["reason"] == "manual");
        let unsaid = |told: &str, stored: &str| compactions && told == "failed" && stored == "succeeded";
        assert_eq!(told.len(), stored.len(), "{name}: {told:?} for {stored:?}");
        for (told, stored) in told.iter().zip(&stored) {
            assert!(told == stored || unsaid(told, stored), "{name}: {told} for {stored}");
        }
        let users: BTreeSet<&str> = rows.iter().filter(|r| r["type"] == "user").filter_map(|r| r["id"].as_str()).collect();
        for (_, prompt, text) in &played.sent {
            let stages: Vec<PromptStage> = played
                .events
                .iter()
                .filter_map(|e| if let ChatEvent::Prompt { prompt: p, stage } = e { (p == prompt).then_some(*stage) } else { None })
                .collect();
            let ended = stages.iter().filter(|s| matches!(s, PromptStage::Completed | PromptStage::Cancelled)).count();
            let runs = played.wire.in_turn() && Some(prompt) == played.sent.last().map(|(_, p, _)| p);
            assert_eq!(ended, usize::from(!runs), "{name}: {prompt:?} {text:?} went {stages:?}");
        }
        assert!(played.names.iter().filter(|(_, ours)| users.contains(ours.as_str())).count() <= played.sent.len());
    }
}

/// Another client's sessions, as a chat that only listens sees them: with two clients at once, requests closed in every
/// way and calls made twice.
#[test]
fn a_chat_that_only_listens_shows_the_turns_and_cards_of_others_as_long_as_they_last() {
    let mut cards = 0;
    for name in ["cards-closed", "repeated-calls", "two-clients-one-session"] {
        let records = fixture(name);
        // One of the two clients' streams, which said the same.
        let events: Vec<&Value> = records.iter().filter(|r| r["dir"] == "event" && r["stream"] != "terminal").collect();
        for (session, folder) in sessions(&records) {
            let mut played = Played::open(&session, &folder);
            let own = |kind: &str| {
                events
                    .iter()
                    .filter(|r| {
                        r["event"]["type"].as_str().is_some_and(|t| t.starts_with(kind)) && r["event"]["data"]["sessionID"] == *session
                    })
                    .count()
            };
            let mut open = BTreeSet::new();
            for record in &events {
                let before = played.events.len();
                played.play(record, &BTreeMap::new());
                for event in &played.events[before..] {
                    match event {
                        ChatEvent::Request { card } => {
                            cards += 1;
                            assert!(open.insert((card.id.clone(), card.detached)), "{name}: {} twice", card.id);
                        }
                        ChatEvent::RequestCancelled { request } => {
                            let shown = open.iter().find(|(id, _)| id == request).cloned();
                            assert!(shown.is_some_and(|card| open.remove(&card)), "{name}: {request} was not shown");
                        }
                        _ => {}
                    }
                }
                let (kind, data) = (record["event"]["type"].as_str().unwrap_or_default(), &record["event"]["data"]);
                if ["permission.replied", "form.replied", "form.cancelled"].contains(&kind) {
                    let answered = data["requestID"].as_str().or(data["id"].as_str()).unwrap_or_default();
                    assert!(open.iter().all(|(id, _)| id != answered), "{name}: {answered} is shown though it was answered");
                }
                let own = open.iter().filter(|(_, detached)| !detached).count();
                assert!(own == 0 || played.wire.in_turn(), "{name}: {open:?} outlived the turn of {session}");
            }
            let started = own("session.execution.started");
            let ended = own("session.execution.") - started;
            let told = played.events.iter().filter(|e| matches!(e, ChatEvent::TurnEnded { .. })).count();
            assert_eq!((told, played.wire.in_turn()), (ended, started > ended), "{name}: {session}");
            assert_eq!(played.calls.iter().filter(|c| c.path.ends_with("/interrupt") || c.path.contains("/reply")).count(), 0);
        }
    }
    assert!(cards >= 10, "{cards} cards were shown");
}

/// The calls ccm makes for the user's answers are those that got the recorded results.
#[test]
fn each_card_is_answered_as_the_recording_did() {
    let mut compared = 0;
    for (name, played) in all() {
        let requests = fixture(&name);
        for call in played.calls.iter().filter(|c| c.path.contains("/permission/") || c.path.contains("/form/")) {
            let shape = |path: &str| path.split("message=").next().unwrap_or(path).to_owned();
            let same =
                |r: &&Value| r["path"].as_str().is_some_and(|p| shape(p).replace("/form/", "") == shape(&call.path).replace("/form/", ""));
            let recorded =
                requests.iter().filter(same).find(|r| r["dir"] == "req" && r["body"] == call.body.clone().unwrap_or(Value::Null));
            assert!(recorded.is_some(), "{name}: nobody sent {call:?}");
            compared += 1;
        }
    }
    assert!(compared > 25, "{compared} answers were compared");
}

#[test]
fn what_runs_in_the_background_is_listed_until_it_ends() {
    for (name, kind) in [("jobs", BackgroundTaskKind::Shell), ("subagents", BackgroundTaskKind::Subagent)] {
        let mut kinds = BTreeSet::new();
        for (session, folder) in sessions(&fixture(name)) {
            let played = play(name, &session, &folder);
            let lists: Vec<_> = played
                .events
                .iter()
                .filter_map(|e| if let ChatEvent::BackgroundTasks { tasks } = e { Some(tasks) } else { None })
                .collect();
            for task in lists.iter().flat_map(|t| t.iter()) {
                assert!(task.can_stop && !task.title.is_empty() && task.started_at_ms.is_some(), "{task:?}");
                kinds.insert(format!("{:?}", task.kind));
            }
            assert!(lists.last().is_none_or(|t| t.is_empty()), "{name}: {:?} never ended", lists.last());
        }
        assert!(kinds.contains(&format!("{kind:?}")), "{name}: {kinds:?}");
    }
}
