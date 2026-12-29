//! The activity row's clock format and the line `row_line` reads for each step, retry and end of the host's `Activity`.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{
    Activity, BackgroundTask, BackgroundTaskKind, BackgroundTaskRelation, HostPhase, RunState, TurnEnd, TurnOutcome,
};

use super::*;

const C: Provider = Provider::Claude;

fn turn(label: Option<&str>) -> Activity {
    Activity { label: label.map(str::to_string), since_ms: Some(5000), turn_since_ms: Some(1000), ..Activity::default() }
}

fn live(a: &Activity, run: RunState, now: i64) -> Option<RowLine> {
    row_line(Some(a), HostPhase::Live, run, C, now)
}

fn line(a: &Activity, now: i64) -> RowLine {
    live(a, RunState::Running, now).unwrap_or_else(|| panic!("a row for {a:?}"))
}

#[test]
fn durations_round_up_to_whole_seconds() {
    for (ms, out) in [
        (0, "1s"),
        (703, "1s"),
        (1000, "1s"),
        (-50, "1s"),
        (1001, "2s"),
        (12_000, "12s"),
        (59_001, "1m 00s"),
        (60_000, "1m 00s"),
        (64_000, "1m 04s"),
        (3_599_000, "59m 59s"),
        (3_600_000, "1h 0m"),
        (7_400_000, "2h 3m"),
    ] {
        assert_eq!(format_duration(ms), out, "{ms}");
    }
}

#[test]
fn a_step_shows_its_phrase_and_both_clocks() {
    let working = line(&turn(None), 17_000);
    assert_eq!((working.icon, working.phrase.as_str()), (Icon::Working, "Working"));
    assert_eq!((working.step_time.as_deref(), working.turn_time.as_deref()), (Some("12s"), Some("16s")));
    assert_eq!(line(&turn(Some("requesting")), 17_000).phrase, "Working");
    assert_eq!(line(&turn(Some("responding")), 17_000).phrase, "Writing");
    assert_eq!(line(&turn(Some("compacting")), 17_000).phrase, "Compacting the conversation");
    assert_eq!(line(&turn(Some("tool:Bash")), 17_000).phrase, "Running Bash");
    assert_eq!(line(&turn(Some("tool:mcp__deployer__fetch_logs")), 17_000).phrase, "Running deployer · fetch_logs");
    let thinking = line(&Activity { tokens: Some(12_345), ..turn(Some("thinking")) }, 17_000);
    assert_eq!((thinking.phrase.as_str(), thinking.tokens.as_deref()), ("Thinking", Some("12,345 tokens")));
    assert_eq!(line(&turn(Some("thinking")), 17_000).tokens, None);
    let waiting = live(&turn(Some("tool:Bash")), RunState::RequiresAction, 17_000).unwrap_or_else(|| panic!("a row"));
    assert_eq!((waiting.icon, waiting.phrase.as_str()), (Icon::Still, "Waiting for your answer"));
    assert_eq!((waiting.step_time, waiting.turn_time.as_deref()), (None, Some("16s")), "only the turn's clock");
    assert_eq!(line(&turn(Some("tool:Bash")), 17_000).tooltip(), "Running Bash · 12s · 16s");
}

#[test]
fn only_a_turn_writing_its_reply_is_writing() {
    assert!(line(&turn(Some("responding")), 17_000).writing);
    for label in [None, Some("thinking"), Some("tool:Bash"), Some("retrying"), Some("background")] {
        assert!(!line(&turn(label), 17_000).writing, "{label:?}");
    }
    let waiting = live(&turn(Some("responding")), RunState::RequiresAction, 17_000).unwrap_or_else(|| panic!("a row"));
    assert!(!waiting.writing, "waiting on a card");
    assert!(!line(&ended(TurnOutcome::Done, 1), 0).writing, "an ended turn");
}

#[test]
fn a_retry_counts_down_then_up() {
    let retry = Activity {
        retry: Some((2, 10)),
        retry_cause: Some("server".into()),
        since_ms: Some(16_000),
        retry_at_ms: Some(19_000),
        ..turn(Some("retrying"))
    };
    let at = |now| line(&retry, now);
    let first = at(16_000);
    assert_eq!((first.phrase.as_str(), first.countdown.as_deref()), ("Retrying in 3s (attempt 2 of 10)", Some("3s")));
    assert_eq!((first.cause.as_deref(), first.step_time), (Some("Claude's servers had a problem"), None));
    assert_eq!(at(17_500).phrase, "Retrying in 2s (attempt 2 of 10)");
    let out = at(19_000);
    assert_eq!((out.phrase.as_str(), out.step_time.as_deref(), out.countdown), ("Retrying (attempt 2 of 10)", Some("1s"), None));
    let later = at(24_000);
    assert_eq!((later.step_time.as_deref(), later.turn_time.as_deref()), (Some("5s"), Some("23s")));
    let named = |cause: &str, provider| {
        let a = Activity { retry_cause: Some(cause.into()), ..retry.clone() };
        row_line(Some(&a), HostPhase::Live, RunState::Running, provider, 16_000).and_then(|l| l.cause)
    };
    assert_eq!(named("rate_limited", C).as_deref(), Some("Claude asked to slow down"));
    assert_eq!(named("unreachable", C).as_deref(), Some("Couldn't reach Claude's servers"));
    assert_eq!(named("other", C).as_deref(), Some("The last try failed"));
    assert_eq!(named("server", Provider::Agy).as_deref(), Some("Antigravity's servers had a problem"));
    let opencode = ["server", "rate_limited", "unreachable"].map(|cause| named(cause, Provider::OpenCode).unwrap_or_default());
    let says = ["The model provider had a problem", "The model provider asked to slow down", "Couldn't reach the model provider"];
    assert_eq!(opencode, says, "OpenCode has no servers of its own there");
}

#[test]
fn a_turn_whose_service_is_away_says_so_with_no_count_of_tries() {
    let away = |cause: &str| {
        let a = Activity { retry_cause: Some(cause.into()), ..turn(Some("retrying")) };
        row_line(Some(&a), HostPhase::Live, RunState::Running, Provider::OpenCode, 17_000).unwrap()
    };
    let (crashed, stopped) = (away("service_restarting"), away("service_stopped"));
    assert_eq!((crashed.icon, crashed.phrase.as_str()), (Icon::Working, "OpenCode's service stopped answering; starting it again"));
    let says = "OpenCode's service is stopped; your next message resumes this turn";
    assert_eq!((stopped.icon, stopped.phrase.as_str()), (Icon::Still, says));
    for line in [crashed, stopped] {
        assert_eq!((line.cause, line.countdown, line.step_time.as_deref()), (None, None, Some("12s")));
    }
}

fn ended(outcome: TurnOutcome, background: u32) -> Activity {
    Activity { ended: Some(TurnEnd { outcome, took_ms: 64_000 }), background, ..Activity::default() }
}

#[test]
fn a_finished_turn_says_how_it_ended_without_clocks() {
    let done = line(&ended(TurnOutcome::Done, 0), 99_000);
    assert_eq!((done.icon, done.phrase.as_str(), done.ended), (Icon::Done, "Done in 1m 04s", Some(TurnOutcome::Done)));
    assert_eq!((done.next_tick_ms(99_000), done.step_time, done.turn_time), (None, None, None));
    let stopped = line(&ended(TurnOutcome::Stopped, 0), 99_000);
    assert_eq!((stopped.icon, stopped.phrase.as_str(), stopped.ended), (Icon::None, "Stopped after 1m 04s", Some(TurnOutcome::Stopped)));
    let failed = line(&ended(TurnOutcome::Failed, 0), 99_000);
    assert_eq!((failed.icon, failed.phrase.as_str()), (Icon::None, "Failed after 1m 04s"));
    let busy = live(&ended(TurnOutcome::Done, 1), RunState::Running, 0).unwrap_or_else(|| panic!("a row"));
    assert_eq!((busy.icon, busy.background.as_deref()), (Icon::Working, Some("1 task running in the background")));
    let idle = live(&ended(TurnOutcome::Done, 2), RunState::Idle, 0).unwrap_or_else(|| panic!("a row"));
    assert_eq!((idle.icon, idle.background.as_deref()), (Icon::Still, Some("2 tasks running in the background")));
    assert_eq!(live(&Activity::default(), RunState::Idle, 0), None, "nothing ended, nothing running");
}

#[test]
fn the_host_phase_decides_whether_the_row_says_anything() {
    let starting = row_line(None, HostPhase::Starting, RunState::Idle, Provider::Agy, 0).unwrap_or_else(|| panic!("a row"));
    assert_eq!((starting.icon, starting.phrase.as_str(), starting.turn_time), (Icon::Working, "Starting Antigravity…", None));
    assert_eq!(row_line(None, HostPhase::Live, RunState::Running, C, 0), None);
    for phase in [HostPhase::None, HostPhase::Exited, HostPhase::Closing] {
        assert_eq!(row_line(Some(&turn(None)), phase, RunState::Running, C, 0), None, "{phase:?}");
    }
}

#[test]
fn the_clock_rearms_for_the_next_figure() {
    let working = line(&turn(None), 17_000);
    // The step's clock shows 12s until 17,001 past its start; the turn's 16s until 16,001 past its own.
    assert_eq!(working.next_tick_ms(17_000), Some(1));
    assert_eq!(working.next_tick_ms(17_001), Some(1000));
    let retry = Activity { retry: Some((1, 3)), since_ms: Some(16_000), retry_at_ms: Some(19_000), ..turn(Some("retrying")) };
    let counting = Activity { turn_since_ms: None, ..retry };
    assert_eq!(line(&counting, 16_000).next_tick_ms(16_000), Some(1000), "3s until 2,000 left");
    assert_eq!(line(&counting, 16_500).next_tick_ms(16_500), Some(500));
    assert_eq!(line(&counting, 18_200).next_tick_ms(18_200), Some(800), "1s until the retry goes out");
}

#[test]
fn agy_work_after_its_reply_and_its_steers_have_their_own_words() {
    let detached = row_line(Some(&turn(Some("background"))), HostPhase::Live, RunState::Running, Provider::Agy, 6000);
    let detached = detached.unwrap_or_else(|| panic!("a row"));
    assert_eq!((detached.icon, detached.phrase.as_str()), (Icon::Working, "Antigravity is working in the background"));
    assert_eq!(steered(0), None);
    assert_eq!(steered(1).as_deref(), Some("1 message steered in"));
    assert_eq!(steered(3).as_deref(), Some("3 messages steered in"));
}

fn task(id: &str, relation: BackgroundTaskRelation) -> BackgroundTask {
    BackgroundTask {
        id: id.into(),
        kind: BackgroundTaskKind::Shell,
        title: format!("Task {id}"),
        detail: None,
        started_at_ms: Some(0),
        relation,
        can_stop: true,
        tool_use_id: None,
    }
}

#[test]
fn named_background_tasks_leave_the_end_line_to_the_chip() {
    let tasks = vec![task("a", BackgroundTaskRelation::Running)];
    let between = Activity { background_tasks: tasks.clone(), ..ended(TurnOutcome::Done, 1) };
    let idle = live(&between, RunState::Idle, 0).unwrap_or_else(|| panic!("a row"));
    assert_eq!((idle.icon, idle.phrase.as_str(), idle.background), (Icon::Still, "Done in 1m 04s", None), "the chip names them");
    // A stale `background` label (Agy's detached stretch) gives way to the end line once tasks are named.
    let detached = Activity { label: Some("background".into()), background_tasks: tasks, ..ended(TurnOutcome::Done, 1) };
    let row = row_line(Some(&detached), HostPhase::Live, RunState::Idle, Provider::Agy, 0).unwrap_or_else(|| panic!("a row"));
    assert_eq!(row.phrase, "Done in 1m 04s");
}

#[test]
fn an_open_agy_turn_says_what_it_waits_on() {
    let waiting = |tasks: Vec<BackgroundTask>| {
        let a = Activity { background_tasks: tasks, ..turn(Some(WAITING_TASKS)) };
        row_line(Some(&a), HostPhase::Live, RunState::Running, Provider::Agy, 6000).map(|l| (l.icon, l.phrase))
    };
    let one = vec![task("a", BackgroundTaskRelation::Waiting), task("d", BackgroundTaskRelation::Daemon)];
    assert_eq!(waiting(one), Some((Icon::Working, "Waiting on Task a".into())), "a daemon is not waited on");
    let two = vec![task("a", BackgroundTaskRelation::Waiting), task("b", BackgroundTaskRelation::Waiting)];
    assert_eq!(waiting(two), Some((Icon::Working, "Waiting on 2 tasks".into())));
    assert_eq!(waiting(vec![task("d", BackgroundTaskRelation::Daemon)]), Some((Icon::Working, "Working".into())));
}
