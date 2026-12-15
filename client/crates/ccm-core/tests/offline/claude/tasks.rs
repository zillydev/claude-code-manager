//! Claude's background tasks as the translator names them from recorded runs: a backgrounded Bash with its command, a
//! background Agent with its type and progress, a slow foreground Bash never listed, an `ambient` task left out, and
//! `stop_task`'s wire, whose `{}` answer says nothing (the task's leaving the list is its stop).

use ccm_core::claude::Translator;
use ccm_core::driver::DriverInput;
use ccm_domain::backend::chat::{BackgroundTask, BackgroundTaskKind, BackgroundTaskRelation, ChatEvent, STOP_TASK};
use serde_json::{Value, json};

use super::{events, recording};

/// Every task list the events carry, in order.
fn lists(events: &[ChatEvent]) -> Vec<Vec<BackgroundTask>> {
    events.iter().filter_map(|e| if let ChatEvent::BackgroundTasks { tasks } = e { Some(tasks.clone()) } else { None }).collect()
}

fn translator() -> Translator {
    let mut t = Translator::new(&recording("question").session(), None);
    t.start();
    t
}

fn system(subtype: &str, fields: Value) -> String {
    let mut line = json!({ "type": "system", "subtype": subtype });
    for (key, value) in fields.as_object().into_iter().flatten() {
        line[key] = value.clone();
    }
    line.to_string()
}

#[test]
fn a_backgrounded_bash_is_listed_with_its_command_until_it_ends() {
    let lists = lists(&events(&recording("background")));
    let Some(first) = lists.iter().find(|l| !l.is_empty()) else { panic!("no task listed: {lists:?}") };
    let [task] = first.as_slice() else { panic!("one task: {first:?}") };
    assert_eq!(
        (task.id.as_str(), task.kind, task.title.as_str(), task.relation, task.can_stop),
        ("bmo9puznm", BackgroundTaskKind::Shell, "Run delayed echo in background", BackgroundTaskRelation::Running, true)
    );
    let last = lists.iter().rev().find(|l| !l.is_empty()).and_then(|l| l.first());
    assert_eq!(last.and_then(|t| t.detail.as_deref()), Some("sleep 6; echo bg-done"), "task_started joins the Bash call's command");
    assert_eq!(last.and_then(|t| t.tool_use_id.as_deref()), Some("toolu_01My2bQ7y9fH6iB2JVLPp3yB"));
    assert!(last.is_some_and(|t| t.started_at_ms.is_some()), "no start_time: the arrival stands in");
    assert_eq!(lists.last().map(Vec::len), Some(0), "the empty list ends it");
}

#[test]
fn a_background_agent_shows_its_type_then_its_progress() {
    let lists = lists(&events(&recording("subagent")));
    let details: Vec<Option<String>> = lists.iter().filter_map(|l| l.first()).map(|t| t.detail.clone()).collect();
    let Some(task) = lists.iter().find_map(|l| l.first()) else { panic!("no agent listed") };
    assert_eq!((task.kind, task.title.as_str()), (BackgroundTaskKind::Subagent, "Read notes.txt first line"));
    assert_eq!(details.first().cloned().flatten().as_deref(), Some("general-purpose"));
    assert!(details.contains(&Some("general-purpose · Reading notes.txt".into())), "task_progress adds what it does: {details:?}");
    assert_eq!(lists.last().map(Vec::len), Some(0));
}

#[test]
fn a_slow_foreground_bash_never_enters_the_list() {
    let control = events(&recording("control"));
    let listed: Vec<String> = lists(&control).into_iter().flatten().map(|t| t.id).collect();
    assert!(!listed.contains(&"b5728d89z".to_string()), "is_backgrounded: false stays out: {listed:?}");
    let mut t = translator();
    let started = system("task_started", json!({ "task_id": "fg", "is_backgrounded": false, "task_type": "local_bash" }));
    assert!(lists(&t.feed(&started, 5).events).is_empty(), "a foreground task alone changes nothing");
}

#[test]
fn an_ambient_task_is_left_out_and_a_start_time_is_kept() {
    let mut t = translator();
    let listed = json!([
        { "task_id": "w1", "task_type": "local_workflow", "description": "Nightly audit", "start_time": 1_000 },
        { "task_id": "m1", "task_type": "monitor", "description": "Claude's own", "ambient": true },
        { "task_id": "x1", "task_type": "something_new" },
    ]);
    let fed = t.feed(&system("background_tasks_changed", json!({ "tasks": listed })), 9_000);
    let [tasks] = lists(&fed.events).try_into().unwrap_or_else(|l: Vec<_>| panic!("one list: {l:?}"));
    let shown: Vec<(&str, BackgroundTaskKind, Option<i64>)> = tasks.iter().map(|t| (t.id.as_str(), t.kind, t.started_at_ms)).collect();
    assert_eq!(shown, [("w1", BackgroundTaskKind::Workflow, Some(1_000)), ("x1", BackgroundTaskKind::Other, Some(9_000))]);
    assert_eq!(tasks[1].title, "Background task", "an unnamed task still reads as something");
    let count =
        fed.events.iter().rev().find_map(|e| if let ChatEvent::Activity { activity } = e { Some(activity.background) } else { None });
    assert_eq!(count, Some(2), "the ambient one is not counted either");
}

#[test]
fn stop_task_writes_its_request_and_only_the_list_confirms_the_stop() {
    let mut t = translator();
    t.feed(&system("background_tasks_changed", json!({ "tasks": [{ "task_id": "b1", "task_type": "local_bash" }] })), 10);
    let lines = t.input(DriverInput::StopTask { task: "b1".into() }).unwrap_or_else(|e| panic!("{e}"));
    let [line] = lines.as_slice() else { panic!("one line: {lines:?}") };
    let sent: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((sent["type"].as_str(), &sent["request"]), (Some("control_request"), &json!({ "subtype": "stop_task", "task_id": "b1" })));
    let id = sent["request_id"].as_str().unwrap_or_default().to_string();
    // As claude 2.1.347 orders them: the task's own events, the empty list, then `{}`.
    let killed = system("task_updated", json!({ "task_id": "b1", "patch": { "status": "killed" } }));
    let note = system("task_notification", json!({ "task_id": "b1", "status": "stopped" }));
    let emptied = system("background_tasks_changed", json!({ "tasks": [] }));
    let answered = json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": {} } });
    let mut seen = Vec::new();
    for line in [killed, note, emptied, answered.to_string()] {
        seen.push(t.feed(&line, 20).events);
    }
    assert!(lists(&seen[0]).is_empty() && lists(&seen[1]).is_empty(), "the kill and its notice leave the list to say so");
    assert_eq!(lists(&seen[2]), [Vec::<BackgroundTask>::new()]);
    assert!(seen[3].is_empty(), "{{}} says nothing: {:?}", seen[3]);
    let again = t.input(DriverInput::StopTask { task: "gone".into() }).unwrap_or_else(|e| panic!("{e}"));
    let id = serde_json::from_str::<Value>(&again[0]).map(|v| v["request_id"].clone()).unwrap_or_default();
    let refused = json!({ "type": "control_response", "response": { "subtype": "error", "request_id": id, "error": "no such task" } });
    let events = t.feed(&refused.to_string(), 30).events;
    assert!(
        events.iter().any(|e| matches!(e, ChatEvent::Refused { what, .. } if what == STOP_TASK)),
        "a refusal clears the window's Stopping…: {events:?}"
    );
}
