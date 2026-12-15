//! The host's activity clock over a turn: when it began, how it ended and for
//! how long, what a local command, an idle and an exit leave, detached work counted with the background tasks, and the
//! task inventory carried through every stamp until the host exits.

use crate::backend::chat::{
    Activity, BackgroundTask, BackgroundTaskKind, BackgroundTaskRelation, ChatEvent, HostExit, PromptId, PromptStage, RunState, TurnEnd,
    TurnOutcome,
};
use crate::machines::host::{TurnClock, between_turns};

fn run(run: RunState) -> ChatEvent {
    ChatEvent::Run { run }
}

fn ended(ok: bool, interrupted: bool, local: bool) -> ChatEvent {
    ChatEvent::TurnEnded { ok, interrupted, local, text: None }
}

fn label(label: &str) -> Activity {
    Activity { label: Some(label.into()), since_ms: Some(1), ..Activity::default() }
}

#[test]
fn a_turn_is_timed_from_its_start_to_its_end() {
    let mut clock = TurnClock::new();
    assert!(clock.event(&run(RunState::Running), 100));
    assert!(!clock.event(&ChatEvent::Activity { activity: label("requesting") }, 150), "requesting keeps the turn's clock");
    assert!(!clock.event(&ChatEvent::Prompt { prompt: PromptId("p".into()), stage: PromptStage::Started }, 160));
    assert_eq!((clock.since(), clock.ended()), (Some(100), None));
    let stamped = clock.stamp(label("thinking"));
    assert_eq!((stamped.turn_since_ms, stamped.ended, stamped.label.as_deref()), (Some(100), None, Some("thinking")));
    assert!(clock.event(&ended(true, false, false), 2_600));
    let done = Some(TurnEnd { outcome: TurnOutcome::Done, took_ms: 2_500 });
    assert_eq!((clock.since(), clock.ended()), (None, done));
    assert!(!clock.event(&run(RunState::Idle), 2_700), "the idle after the end keeps it");
    assert!(clock.event(&run(RunState::Running), 5_000), "the next turn clears it");
    assert_eq!((clock.since(), clock.ended()), (Some(5_000), None));
}

#[test]
fn a_stop_and_a_failure_end_as_such_and_a_local_command_leaves_no_end() {
    let outcome = |event: ChatEvent| {
        let mut clock = TurnClock::new();
        clock.event(&run(RunState::Running), 0);
        clock.event(&event, 3_000);
        clock.ended()
    };
    assert_eq!(outcome(ended(false, true, false)), Some(TurnEnd { outcome: TurnOutcome::Stopped, took_ms: 3_000 }));
    assert_eq!(outcome(ended(true, true, false)), Some(TurnEnd { outcome: TurnOutcome::Stopped, took_ms: 3_000 }), "agy's ok stop");
    assert_eq!(outcome(ended(false, false, false)), Some(TurnEnd { outcome: TurnOutcome::Failed, took_ms: 3_000 }));
    assert_eq!(outcome(ended(true, false, true)), None);
    assert_eq!(outcome(run(RunState::Idle)), None, "an idle with no end leaves none");
}

#[test]
fn a_request_with_no_prompt_begins_a_turn_and_an_end_with_none_begun_is_nothing() {
    let mut clock = TurnClock::new();
    assert!(!clock.event(&ended(true, false, false), 10));
    assert!(clock.event(&ChatEvent::Activity { activity: label("requesting") }, 20));
    assert_eq!(clock.since(), Some(20));
}

#[test]
fn detached_work_counts_as_background_until_it_ends_and_an_exit_resets_everything() {
    let mut clock = TurnClock::new();
    clock.event(&run(RunState::Running), 0);
    clock.event(&ended(true, false, false), 1_000);
    assert!(clock.event(&ChatEvent::Detached { active: true }, 1_100));
    let row = clock.stamp(label("background"));
    assert_eq!((row.background, row.ended.map(|e| e.took_ms)), (1, Some(1_000)), "the end line stays under the background");
    assert_eq!(clock.stamp(Activity { background: 3, ..Activity::default() }).background, 3, "Claude's own count wins when higher");
    assert!(clock.event(&ChatEvent::Detached { active: false }, 1_200));
    assert_eq!(clock.stamp(Activity::default()).background, 0);
    let exit = HostExit { code: Some(1), stderr_tail: Vec::new(), closed: false, at_start: false, during_turn: false, spawn_failed: false };
    assert!(clock.event(&ChatEvent::Exit { exit }, 1_300));
    assert_eq!(clock, TurnClock::new());
}

#[test]
fn between_turns_keeps_only_background_work() {
    let busy = Activity { tokens: Some(9), retry: Some((1, 2)), retry_cause: Some("server".into()), background: 2, ..label("thinking") };
    assert_eq!(between_turns(&busy), Activity { background: 2, ..Activity::default() });
    let background = label("background");
    assert_eq!(between_turns(&background), background);
}

fn task(id: &str) -> BackgroundTask {
    BackgroundTask {
        id: id.into(),
        kind: BackgroundTaskKind::Shell,
        title: format!("Run {id}"),
        detail: Some("npm run dev".into()),
        started_at_ms: Some(50),
        relation: BackgroundTaskRelation::Running,
        can_stop: true,
        tool_use_id: None,
    }
}

#[test]
fn the_task_inventory_rides_every_stamp_through_the_turns_end_and_an_exit_clears_it() {
    let mut clock = TurnClock::new();
    clock.event(&run(RunState::Running), 0);
    let tasks = ChatEvent::BackgroundTasks { tasks: vec![task("a"), task("b")] };
    assert!(clock.event(&tasks, 100), "a new inventory changes the row");
    assert!(!clock.event(&tasks, 120), "the same one does not");
    let mid = clock.stamp(label("thinking"));
    assert_eq!((mid.background, mid.background_tasks.len()), (2, 2), "the count follows the list");
    clock.event(&ended(true, false, false), 1_000);
    // The host keeps the driver's step between turns; the tasks come from the clock, not the step.
    let step = between_turns(&mid);
    assert_eq!(step.background_tasks, mid.background_tasks, "between_turns keeps the tasks");
    let after = clock.stamp(step);
    assert_eq!((after.label, after.background, after.background_tasks.len()), (None, 2, 2));
    assert!(after.ended.is_some(), "the end line draws beside the tasks");
    let one = ChatEvent::BackgroundTasks { tasks: vec![task("b")] };
    clock.event(&one, 1_500);
    assert_eq!(clock.stamp(Activity::default()).background_tasks, vec![task("b")]);
    let driver = Activity { background: 3, ..Activity::default() };
    assert_eq!(clock.stamp(driver).background, 3, "a driver that counts more than it names keeps its count");
    clock.event(&ChatEvent::Exit { exit: exit() }, 2_000);
    let gone = clock.stamp(Activity::default());
    assert_eq!((gone.background, gone.background_tasks.len()), (0, 0), "an exited host runs nothing");
}

#[test]
fn an_activity_written_before_tasks_were_named_still_reads() {
    let old = r#"{"label":null,"since_ms":null,"retry":null,"tokens":null,"background":1}"#;
    let read: Activity = serde_json::from_str(old).unwrap_or_else(|e| panic!("old activity: {e}"));
    assert_eq!((read.background, read.background_tasks.len()), (1, 0));
    let t: BackgroundTask = serde_json::from_str(r#"{"id":"x","kind":"subagent","title":"Audit"}"#).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((t.relation, t.can_stop, t.detail), (BackgroundTaskRelation::Running, false, None));
}

fn exit() -> HostExit {
    HostExit { code: Some(1), stderr_tail: Vec::new(), closed: false, at_start: false, during_turn: false, spawn_failed: false }
}
