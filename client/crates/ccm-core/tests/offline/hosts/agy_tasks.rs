//! An Agy host's background tasks as its steps and subagents say: its running command waits and its timer is a daemon,
//! neither stoppable alone; a row an earlier host left `RUNNING` never shows; a finished step leaves on the next disk
//! sync, a live subagent joins, and the host's exit clears them all, its snapshot with them.

use ccm_domain::backend::chat::{
    Activity, BackgroundTaskKind, BackgroundTaskRelation, BlockKind, ChatEvent, PromptStage, RunState, SendMode,
};
use ccm_domain::machines::queue::ComposerTurn;
use ccm_domain::session::{Provider, SessionId};
use claude_code_manager_core::store::agy::proto::{Field, Value, encode};
use claude_code_manager_core::store::agy::testkit::{SummaryFixture, write_summaries};

use super::agy::{info, step};
use super::script::{Factory, next};
use super::{Harness, snapshot};
use crate::MAIN;

fn bytes(number: u32, b: &[u8]) -> Field<'_> {
    Field { number, value: Value::Bytes(b) }
}

fn varint(number: u32, v: u64) -> Field<'static> {
    Field { number, value: Value::Varint(v) }
}

/// `s`'s database with the columns a background step fills.
fn tasks_db(h: &Harness, s: &SessionId) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(h.agy_db(s)).unwrap_or_else(|e| panic!("{e}"));
    let schema = "CREATE TABLE steps (idx integer PRIMARY KEY, step_type integer, status integer, error_details blob, \
                  step_payload blob, metadata blob, task_details blob)";
    db.execute(schema, []).unwrap_or_else(|e| panic!("{e}"));
    db
}

/// A generic step agy runs (`status` 2) for `tool`'s call, its `task_details` as agy 1.5.31 writes them.
fn task(db: &rusqlite::Connection, idx: i64, tool: &str, (description, title): (&str, &str), daemon: bool, at_s: u64) {
    let id = format!("trajectory/task-{idx}");
    let created = encode(&[varint(1, at_s)]);
    let call = encode(&[bytes(1, format!("call_{idx}").as_bytes()), bytes(2, tool.as_bytes())]);
    let metadata = encode(&[bytes(1, &created), bytes(4, &call)]);
    let mut details = vec![bytes(1, id.as_bytes()), bytes(4, description.as_bytes()), bytes(7, title.as_bytes())];
    if daemon {
        details.push(varint(6, 1));
    }
    let details = encode(&details);
    db.execute(
        "INSERT INTO steps (idx, step_type, status, metadata, task_details) VALUES (?1, 132, 2, ?2, ?3)",
        rusqlite::params![idx, metadata, details],
    )
    .unwrap_or_else(|e| panic!("{e}"));
}

fn latest(events: &[ChatEvent]) -> Option<Vec<(String, BackgroundTaskKind, BackgroundTaskRelation, bool)>> {
    events.iter().rev().find_map(|e| match e {
        ChatEvent::BackgroundTasks { tasks } => Some(tasks.iter().map(|t| (t.title.clone(), t.kind, t.relation, t.can_stop)).collect()),
        _ => None,
    })
}

#[test]
fn an_agy_hosts_running_steps_and_live_subagents_are_its_tasks_until_it_exits() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let db = tasks_db(&h, &s);
    step(&db, 0, 14, 3);
    task(&db, 1, "run_command", ("npm run dev", "Left by a killed host"), false, 1_000);
    let prompt = h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(info("1.5.31", None));
    host.say(ChatEvent::Prompt { prompt, stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    task(&db, 2, "run_command", ("cargo test --workspace", "Workspace unit tests"), false, 2_000);
    task(&db, 3, "schedule", ("*/5 * * * * Poll GitHub Actions status", "Every 5m · check CI"), true, 3_000);
    host.say(ChatEvent::BlockStart { message_id: "agy-1".into(), index: 0, block: BlockKind::ToolUse, tool_name: None, tool_id: None });
    let first = latest(&h.chats(&s));
    let shell = ("Workspace unit tests".to_string(), BackgroundTaskKind::Shell, BackgroundTaskRelation::Waiting, false);
    let timer = ("Every 5m · check CI".to_string(), BackgroundTaskKind::Timer, BackgroundTaskRelation::Daemon, false);
    assert_eq!(first, Some(vec![shell.clone(), timer.clone()]), "a tool boundary reads them; the earlier host's row stays out");
    let shown = snapshot(&mut h, &s).activity;
    assert_eq!((shown.background, shown.background_tasks[0].detail.as_deref()), (2, Some("cargo test --workspace")));
    assert_eq!(shown.background_tasks[0].started_at_ms, Some(2_000_000));

    db.execute("UPDATE steps SET status = 3 WHERE idx = 2", []).unwrap_or_else(|e| panic!("{e}"));
    let root = h.agy_root.clone();
    let cid = uuid::Uuid::parse_str(s.as_str()).unwrap_or_else(|e| panic!("{e}"));
    let child = uuid::Uuid::new_v4();
    let manifests = root.join("brain").join(s.as_str()).join(".system_generated/subagents");
    std::fs::create_dir_all(&manifests).unwrap_or_else(|e| panic!("{e}"));
    let manifest = serde_json::json!({
        "conversationId": child.to_string(),
        "subagentDescriptor": { "typeName": "self", "role": "Codebase Researcher" },
        "state": "SUBAGENT_STATE_ALIVE",
        "spawnStepIndex": 3,
    });
    std::fs::write(manifests.join(format!("{child}.json")), manifest.to_string()).unwrap_or_else(|e| panic!("{e}"));
    let running = "CASCADE_RUN_STATUS_RUNNING";
    let row = SummaryFixture { id: child, parent: Some(cid), nesting_depth: 1, status: running, ..Default::default() };
    write_summaries(&root, &[SummaryFixture { id: cid, ..Default::default() }, row]);
    h.hosts.before_disk_delta(&s);
    let researcher = ("Codebase Researcher".to_string(), BackgroundTaskKind::Subagent, BackgroundTaskRelation::Waiting, false);
    assert_eq!(latest(&h.chats(&s)), Some(vec![timer, researcher]), "a disk sync drops the finished step and adds the subagent");

    host.crash();
    let gone = snapshot(&mut h, &s).activity;
    assert_eq!((gone.background, gone.background_tasks.len()), (0, 0), "an exited host runs nothing");
}

#[test]
fn detached_work_with_no_rows_names_no_task() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let db = tasks_db(&h, &s);
    step(&db, 0, 14, 3);
    let prompt = h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(info("1.5.31", None));
    host.say(ChatEvent::Prompt { prompt, stage: PromptStage::Started });
    host.say(super::agy::ended());
    host.say(ChatEvent::Detached { active: true });
    h.hosts.before_disk_delta(&s);
    assert_eq!(latest(&h.chats(&s)), None, "no empty list goes out");
    let shown = snapshot(&mut h, &s).activity;
    assert_eq!((shown.background, shown.background_tasks.len()), (1, 0), "the row keeps its detached count and phrase");
}

/// A step agy finishes and a subagent that goes idle say so only in their databases: no wire event comes and no
/// transcript view syncs, yet the host's own watch empties the list, and the count with it.
#[test]
fn tasks_that_end_on_disk_alone_leave_the_list_with_no_wire_event_or_view() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let db = tasks_db(&h, &s);
    step(&db, 0, 14, 3);
    let prompt = h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(info("1.5.31", None));
    host.say(ChatEvent::Prompt { prompt, stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    task(&db, 1, "run_command", ("cargo test --workspace", "Workspace unit tests"), false, 1_000);
    let root = h.agy_root.clone();
    let cid = uuid::Uuid::parse_str(s.as_str()).unwrap_or_else(|e| panic!("{e}"));
    let child = uuid::Uuid::new_v4();
    let manifests = root.join("brain").join(s.as_str()).join(".system_generated/subagents");
    std::fs::create_dir_all(&manifests).unwrap_or_else(|e| panic!("{e}"));
    let manifest =
        serde_json::json!({ "conversationId": child.to_string(), "subagentDescriptor": { "typeName": "self", "role": "Researcher" } });
    std::fs::write(manifests.join(format!("{child}.json")), manifest.to_string()).unwrap_or_else(|e| panic!("{e}"));
    let summaries = |status: &'static str| {
        let row = SummaryFixture { id: child, parent: Some(cid), nesting_depth: 1, status, ..Default::default() };
        write_summaries(&root, &[SummaryFixture { id: cid, ..Default::default() }, row]);
    };
    summaries("CASCADE_RUN_STATUS_RUNNING");
    host.say(ChatEvent::BlockStart { message_id: "agy-1".into(), index: 0, block: BlockKind::ToolUse, tool_name: None, tool_id: None });
    let titles = |e: &ChatEvent| match e {
        ChatEvent::BackgroundTasks { tasks } => Some(tasks.iter().map(|t| t.title.clone()).collect::<Vec<_>>()),
        _ => None,
    };
    let listed = h.chat_until(&s, "both listed", |e| titles(e).is_some_and(|t| t.len() == 2));
    assert_eq!(titles(&listed.event), Some(vec!["Workspace unit tests".to_owned(), "Researcher".to_owned()]));

    db.execute("UPDATE steps SET status = 3 WHERE idx = 1", []).unwrap_or_else(|e| panic!("{e}"));
    let left = h.chat_until(&s, "the finished step gone", |e| titles(e).is_some_and(|t| t.len() == 1));
    assert_eq!(titles(&left.event), Some(vec!["Researcher".to_owned()]), "the step's own database moved");
    summaries("CASCADE_RUN_STATUS_IDLE");
    h.chat_until(&s, "the idle subagent gone", |e| titles(e).is_some_and(|t| t.is_empty()));
    assert_eq!(snapshot(&mut h, &s).activity.background, 0, "the count follows, so `wait --idle` returns");
    host.crash();
}

fn activity(name: &str) -> ChatEvent {
    ChatEvent::Activity { activity: Activity { label: Some(name.into()), ..Activity::default() } }
}

#[test]
fn a_fresh_prompt_stays_foreground_over_a_lagging_waiting_summary() {
    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let db = tasks_db(&h, &s);
    let prompt = h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(info("1.5.31", None));
    let id = uuid::Uuid::parse_str(s.as_str()).unwrap();
    write_summaries(&h.agy_root, &[SummaryFixture { id, not_fully_idle: true, ..Default::default() }]);
    task(&db, 1, "schedule", ("Check CI", "Timer"), false, 1000);
    host.say(ChatEvent::Prompt { prompt, stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    host.say(activity("requesting"));
    h.hosts.before_disk_delta(&s);
    let snap = snapshot(&mut h, &s);
    assert_eq!(snap.activity.background_tasks[0].relation, BackgroundTaskRelation::Waiting);
    let turn = ComposerTurn::of(snap.run, false, Some(&snap.activity), snap.info.as_ref());
    assert_eq!(turn, ComposerTurn::Foreground, "the opening request cannot be a gap between model calls");
    assert_eq!(snap.activity.label.as_deref(), Some("requesting"));
}

#[test]
fn a_parent_can_wait_and_resume_without_its_task_list_changing() {
    use ccm_domain::SessionState;

    let (factory, started) = Factory::new();
    let mut h = Harness::new(factory);
    h.window(MAIN);
    let s = h.session(Provider::Agy);
    let db = tasks_db(&h, &s);
    let root = h.agy_root.clone();
    let id = uuid::Uuid::parse_str(s.as_str()).unwrap();
    let parent = |status| write_summaries(&root, &[SummaryFixture { id, status, not_fully_idle: true, ..Default::default() }]);
    let turn = |h: &mut Harness| {
        h.hosts.before_disk_delta(&s);
        let snap = snapshot(h, &s);
        ComposerTurn::of(snap.run, false, Some(&snap.activity), snap.info.as_ref())
    };
    parent("CASCADE_RUN_STATUS_RUNNING");
    let prompt = h.send(&s, MAIN, "go");
    let host = next(&started);
    host.say(info("1.5.31", None));
    host.say(ChatEvent::Prompt { prompt, stage: PromptStage::Started });
    host.say(ChatEvent::Run { run: RunState::Running });
    host.say(activity("requesting"));
    task(&db, 1, "schedule", ("Check CI", "Timer"), false, 1000);
    host.say(activity("responding"));
    host.say(activity("requesting"));
    assert_eq!(turn(&mut h), ComposerTurn::Foreground, "a task alone cannot identify a background wait");
    let first = h.send(&s, MAIN, "first");
    let second = h.send(&s, MAIN, "second");
    assert_eq!(host.prompts(), [("go".into(), false)], "queued prompts wait while the foreground turn runs");
    parent("CASCADE_RUN_STATUS_IDLE");
    h.hosts.before_disk_delta(&s);
    assert_eq!(
        host.prompts(),
        [("go".into(), false), ("first".into(), true)],
        "the oldest queued prompt drains as soon as only background tasks remain"
    );
    assert_eq!(snapshot(&mut h, &s).withdrawable, std::slice::from_ref(&second), "further queued prompts stay withdrawable");
    assert!(h.hosts.activity().iter().any(|a| a.session == s && a.state == SessionState::Background));
    host.say(ChatEvent::Prompt { prompt: first.clone(), stage: PromptStage::Steering });
    assert_eq!(turn(&mut h), ComposerTurn::Foreground, "the drained prompt owns the turn right away");
    assert!(h.hosts.activity().iter().any(|a| a.session == s && a.state == SessionState::Running));
    host.say(ChatEvent::Prompt { prompt: first, stage: PromptStage::Steered });
    for name in ["thinking", "responding", "tool:run_command"] {
        host.say(activity(name));
        assert_eq!(turn(&mut h), ComposerTurn::Foreground, "wire activity outranks a lagging summary");
    }
    host.say(activity("requesting"));
    assert_eq!(
        host.prompts(),
        [("go".into(), false), ("first".into(), true), ("second".into(), true)],
        "the next queued prompt drains once the first reply enters another background wait"
    );
    host.say(ChatEvent::Prompt { prompt: second.clone(), stage: PromptStage::Steering });
    assert_eq!(snapshot(&mut h, &s).withdrawable, [], "nothing left queued");
    host.say(ChatEvent::Prompt { prompt: second, stage: PromptStage::Steered });
    host.say(activity("responding"));
    host.say(activity("requesting"));
    let wait = turn(&mut h);
    assert_eq!(wait, ComposerTurn::WaitingOnTasks, "an empty queue enters the waiting-on-tasks send state");
    let next = h.send_as(&s, MAIN, "next", wait.send_mode(SendMode::Queue));
    assert_eq!(
        host.prompts(),
        [("go".into(), false), ("first".into(), true), ("second".into(), true), ("next".into(), true)],
        "a fresh send also writes before the first RPC replies"
    );
    host.say(ChatEvent::Prompt { prompt: next, stage: PromptStage::Steering });
    assert_eq!(turn(&mut h), ComposerTurn::Foreground, "the next prompt owns the turn right away");
    parent("CASCADE_RUN_STATUS_RUNNING");
    host.say(activity("responding"));
    assert_eq!(turn(&mut h), ComposerTurn::Foreground);
    db.execute("UPDATE steps SET status = 3 WHERE idx = 1", []).unwrap();
    host.say(super::agy::ended());
    host.say(ChatEvent::Run { run: RunState::Idle });
    assert_eq!(
        host.prompts(),
        [("go".into(), false), ("first".into(), true), ("second".into(), true), ("next".into(), true)],
        "no drained prompt is written twice after release"
    );
    assert_eq!(turn(&mut h), ComposerTurn::Idle);
    assert_eq!(snapshot(&mut h, &s).activity.background, 0);
}
