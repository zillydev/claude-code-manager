//! The host's activity clock, as Tauri's tracker tests (`activity.rs`) time a turn: when it began, how it ended and for
//! how long, what a local command, an idle and an exit leave, and detached work counted with the background tasks.

use crate::backend::chat::{Activity, ChatEvent, HostExit, PromptId, PromptStage, RunState, TurnEnd, TurnOutcome};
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
