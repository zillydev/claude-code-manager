//! Agy's recorded handshake and prompt RPC repeated on one wire, with each end_turn preceded by its own SQLite rows.

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use ccm_core::agy::{AgyDriver, Reconciled};
use ccm_core::driver::{ChatDriver, DriverInput, DriverSpec, Sink};
use ccm_core::timing::AGY_RETRY;
use ccm_domain::backend::chat::{ChatEvent, PromptId, PromptStage, RunState};
use serde_json::Value;

use super::{Run, spec};
use crate::cli::{agy_steps, agy_trace, logged, path};
use crate::{NEVER, field};

const MISSING: &str = "NOT_FOUND (code 404): Requested entity was not found.";
const FAST: [Duration; 2] = [Duration::ZERO; 2];
const HELD: [Duration; 2] = [NEVER; 2];
/// The session the recording's agy mints.
const SESSION: &str = "3ee1c1fb-3d5e-4153-97a1-812e39f37596";

fn start(progress: bool, outcomes: &[Option<&str>], delays: [Duration; 2]) -> Run {
    start_with(progress, outcomes, delays, |_, sink| sink)
}

fn start_with(progress: bool, outcomes: &[Option<&str>], delays: [Duration; 2], setup: impl FnOnce(&mut DriverSpec, Sink) -> Sink) -> Run {
    let home = tempfile::tempdir().unwrap();
    let mut spec = spec(home.path(), false);
    let trace = home.path().join("retry.jsonl");
    spec.program_args[0] = path(&trace);
    let recorded = std::fs::read_to_string(agy_trace("acp-session")).unwrap();
    let lines: Vec<Value> = recorded.lines().take(19).map(|l| serde_json::from_str(l).unwrap()).collect();
    let mut wire = lines[..6].to_vec();
    let mut idx = 0;
    for (i, error) in outcomes.iter().enumerate() {
        let id = i + 6;
        let (mut prompt, mut end) = (lines[13].clone(), lines[18].clone());
        prompt["msg"]["id"] = id.into();
        end["msg"]["id"] = id.into();
        wire.push(prompt);
        let mut rows = vec![(idx, 14, 3, None, None)];
        if (i == 0 && progress) || error.is_none() {
            wire.extend_from_slice(&lines[16..18]);
            rows.push((idx + 1, 15, 3, None, None));
        }
        if let Some(message) = error {
            let payload = field(24, &field(3, &field(2, message.as_bytes())));
            rows.push((idx + 2, 17, 3, None, Some(payload)));
        }
        idx += 3;
        let db = agy_steps(&home.path().join(format!("{i}.db")), &rows);
        spec.program_args.extend(["--append".into(), db, "--before".into(), format!("\"id\":{id}")]);
        wire.push(end);
    }
    std::fs::write(trace, wire.iter().map(|v| v.to_string() + "\n").collect::<String>()).unwrap();
    let (tx, events) = mpsc::channel();
    let sink = Arc::new(move |event| tx.send(event).unwrap());
    let launch = |mut spec, sink| {
        let sink = setup(&mut spec, sink);
        Ok(Box::new(AgyDriver::start(spec, sink)?) as Box<dyn ChatDriver>)
    };
    let driver = Reconciled::wrap_on(spec, sink, launch, Arc::new(|| 7000), delays).unwrap();
    let mut run = Run { home, driver: Box::new(driver), events, seen: Vec::new() };
    run.prompt("p1", "go", false);
    run
}

fn prompts(run: &Run) -> Vec<String> {
    logged(&run.home.path().join("stdin.jsonl"))
        .into_iter()
        .filter(|v| v["method"] == "session/prompt")
        .map(|v| v["params"]["prompt"][0]["text"].as_str().unwrap().to_string())
        .collect()
}

fn retry(run: &mut Run, attempt: u32, delay: Duration) {
    let event = run.until("the retry countdown", |e| matches!(e, ChatEvent::Activity { activity } if activity.retry.is_some()));
    let ChatEvent::Activity { activity } = event else { unreachable!() };
    assert_eq!(activity.label.as_deref(), Some("retrying"));
    assert_eq!(activity.retry, Some((attempt, 2)));
    assert_eq!(activity.retry_cause.as_deref(), Some("server"));
    assert_eq!(activity.since_ms, Some(7000));
    assert_eq!(activity.retry_at_ms, Some(7000 + delay.as_millis() as i64));
}

fn idle(run: &mut Run) {
    run.until("idle", |e| matches!(e, ChatEvent::Run { run: RunState::Idle }));
}

#[test]
fn one_or_two_continuations_keep_a_single_running_turn_and_reset_on_success() {
    for tries in 1..=2 {
        let mut outcomes = vec![Some(MISSING); tries];
        outcomes.extend([None, Some("HTTP 404: nOt_FoUnD"), None]);
        let mut run = start(true, &outcomes, FAST);
        for i in 1..=tries {
            retry(&mut run, i as u32, Duration::ZERO);
            run.until("requesting again", |e| matches!(e, ChatEvent::Activity { activity } if activity.label.as_deref() == Some("requesting") && activity.retry.is_none()));
            assert!(
                !run.seen
                    .iter()
                    .any(|e| matches!(e, ChatEvent::TurnEnded { .. } | ChatEvent::Failure { .. } | ChatEvent::Run { run: RunState::Idle }))
            );
            assert!(!run.seen.iter().any(|e| matches!(e, ChatEvent::Activity { activity } if activity.label.is_none())));
        }
        assert!(matches!(run.turn_ended(), ChatEvent::TurnEnded { ok: true, interrupted: false, .. }));
        idle(&mut run);
        assert_eq!(run.count(|e| matches!(e, ChatEvent::Prompt { stage: PromptStage::Started, .. })), 1);
        assert_eq!(run.count(|e| matches!(e, ChatEvent::PromptSettled { .. })), 1);
        assert_eq!(prompts(&run), [&["go"][..], &vec!["continue"; tries]].concat());
        run.prompt("p2", "next", false);
        retry(&mut run, 1, Duration::ZERO);
        assert!(matches!(run.turn_ended(), ChatEvent::TurnEnded { ok: true, .. }));
        assert_eq!(run.count(|e| matches!(e, ChatEvent::Failure { .. })), 0);
        run.close();
    }
}

#[test]
fn exhausted_or_unrelated_errors_surface_once_on_the_users_prompt() {
    for (progress, errors, attempts, status) in [
        (true, vec![MISSING; 3], 2, 404),
        (false, vec![MISSING], 0, 404),
        (true, vec!["HTTP 404: invalid model"], 0, 404),
        (true, vec![MISSING, "HTTP 500: NOT_FOUND"], 1, 500),
    ] {
        let mut run = start(progress, &errors.iter().copied().map(Some).collect::<Vec<_>>(), FAST);
        idle(&mut run);
        assert_eq!(prompts(&run).len(), attempts + 1);
        assert_eq!(run.count(|e| matches!(e, ChatEvent::TurnEnded { ok: false, .. })), 1);
        let failures: Vec<_> =
            run.seen.iter().filter_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure) } else { None }).collect();
        assert_eq!(failures.len(), 1);
        assert_eq!((failures[0].status, &failures[0].prompts[..]), (Some(status), &[PromptId("p1".into())][..]));
        run.close();
    }
}

#[test]
fn stop_during_backoff_ends_the_turn_without_writing_continue() {
    let mut run = start(true, &[Some(MISSING), None], AGY_RETRY);
    retry(&mut run, 1, Duration::from_millis(1500));
    run.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    assert!(matches!(run.turn_ended(), ChatEvent::TurnEnded { interrupted: true, .. }));
    idle(&mut run);
    run.prompt("p2", "next", false);
    assert!(matches!(run.turn_ended(), ChatEvent::TurnEnded { ok: true, interrupted: false, .. }));
    run.close();
    assert_eq!(prompts(&run), ["go", "next"]);
    assert_eq!(run.count(|e| matches!(e, ChatEvent::Failure { .. })), 0);
}

#[test]
fn a_user_prompt_takes_over_the_wait_and_gets_its_own_budget() {
    let mut run = start(true, &[Some(MISSING), Some(MISSING), None], HELD);
    retry(&mut run, 1, NEVER);
    run.prompt("p2", "instead", true);
    retry(&mut run, 1, NEVER);
    run.prompt("p3", "finish", true);
    assert!(matches!(run.turn_ended(), ChatEvent::TurnEnded { ok: true, .. }));
    run.close();
    assert_eq!(prompts(&run), ["go", "instead", "finish"]);
    assert_eq!(run.count(|e| matches!(e, ChatEvent::Failure { .. })), 0);
}

/// A reader that rebuilds the WAL index holds the write lock for a moment, as `reader` does here for longer.
#[test]
fn the_replay_waits_for_a_reader_that_holds_its_databases_write_lock() {
    let mut run = start(true, &[Some(MISSING), None], HELD);
    retry(&mut run, 1, NEVER);
    let db = ccm_core::agy::steps::conversation_db(&ccm_core::real::agy_store(run.home.path()), SESSION);
    let reader = rusqlite::Connection::open(db).unwrap();
    reader.execute_batch("BEGIN IMMEDIATE").unwrap();
    run.prompt("p2", "next", false);
    run.written_until("the second prompt", |v| v["method"] == "session/prompt" && v["params"]["prompt"][0]["text"] == "next");
    // Long enough for a replay that does not wait to give up.
    ccm_core::timing::poll_interval(Duration::from_millis(200));
    reader.execute_batch("ROLLBACK").unwrap();
    assert!(matches!(run.turn_ended(), ChatEvent::TurnEnded { ok: true, .. }));
    run.close();
}

#[test]
fn closing_during_the_second_wait_cancels_it() {
    let mut run = start(true, &[Some(MISSING), Some(MISSING)], [Duration::ZERO, AGY_RETRY[1]]);
    retry(&mut run, 1, Duration::ZERO);
    retry(&mut run, 2, Duration::from_secs(3));
    assert!(run.close().closed);
    assert_eq!(prompts(&run), ["go", "continue"]);
    assert_eq!(run.count(|e| matches!(e, ChatEvent::TurnEnded { .. } | ChatEvent::Failure { .. })), 0);
}

#[test]
fn stop_after_the_rpc_reply_before_reconciliation_keeps_the_404_and_releases_the_turn() {
    let (replied, reply) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    let wait = Mutex::new(Some(wait));
    let mut run = start_with(true, &[Some(MISSING), Some(MISSING), None], FAST, |_, sink| {
        Arc::new(move |event| {
            // The wire is idle by the time its emitter receives TurnEnded.
            if matches!(event, ChatEvent::TurnEnded { .. })
                && let Some(wait) = wait.lock().unwrap().take()
            {
                replied.send(()).unwrap();
                wait.recv_timeout(NEVER).unwrap();
            }
            sink(event);
        })
    });
    reply.recv_timeout(NEVER).unwrap();
    run.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    resume.send(()).unwrap();
    idle(&mut run);
    assert_eq!(prompts(&run), ["go"], "Stop must inhibit retries even before the timer exists");
    assert_eq!(run.count(|e| matches!(e, ChatEvent::TurnEnded { ok: false, interrupted: false, .. })), 1);
    assert_eq!(run.count(|e| matches!(e, ChatEvent::Failure { failure } if failure.status == Some(404))), 1);
    assert_eq!(run.count(|e| matches!(e, ChatEvent::Activity { activity } if activity.retry.is_some())), 0);
    run.prompt("p2", "next", false);
    retry(&mut run, 1, Duration::ZERO);
    assert!(matches!(run.turn_ended(), ChatEvent::TurnEnded { ok: true, .. }));
    run.close();
    assert_eq!(prompts(&run), ["go", "next", "continue"]);
}

#[test]
fn unexpected_exit_during_the_second_wait_reports_the_404_before_the_crash() {
    let mut run = start_with(true, &[Some(MISSING), Some(MISSING)], [Duration::ZERO, NEVER], |spec, sink| {
        spec.program_args.extend(["--exit-code".into(), "3".into(), "--after".into(), "\"id\":7".into()]);
        sink
    });
    retry(&mut run, 1, Duration::ZERO);
    retry(&mut run, 2, NEVER);
    let event = run.until("unexpected exit", |e| matches!(e, ChatEvent::Exit { .. }));
    let ChatEvent::Exit { exit } = event else { unreachable!() };
    assert_eq!((exit.code, exit.closed, exit.during_turn), (Some(3), false, true));
    assert!(matches!(&run.seen[run.seen.len() - 2], ChatEvent::Failure { failure }
        if failure.status == Some(404) && failure.prompts == [PromptId("p1".into())]));
    assert_eq!(run.count(|e| matches!(e, ChatEvent::Failure { .. } | ChatEvent::TurnEnded { .. })), 1);
    assert_eq!(prompts(&run), ["go", "continue"]);
}

fn parent_status(home: &std::path::Path, status: &str) {
    use claude_code_manager_core::store::agy::testkit::{SummaryFixture, write_summaries};

    let id = uuid::Uuid::parse_str(SESSION).unwrap();
    let root = ccm_core::real::agy_store(home);
    write_summaries(&root, &[SummaryFixture { id, status, not_fully_idle: true, ..Default::default() }]);
}

fn retry_with_task(status: &str, delays: [Duration; 2]) -> Run {
    use ccm_domain::backend::chat::BackgroundTaskRelation;

    let mut run = start_with(true, &[Some(MISSING)], delays, |spec, sink| {
        parent_status(&spec.cwd, status);
        // Keep the 404 last so the driver classifies it when the RPC ends.
        let db = rusqlite::Connection::open(spec.cwd.join("0.db")).unwrap();
        db.execute_batch(
            "ALTER TABLE steps ADD COLUMN metadata BLOB;
             ALTER TABLE steps ADD COLUMN task_details BLOB;
             UPDATE steps SET idx = 3 WHERE idx = 2;",
        )
        .unwrap();
        db.execute("INSERT INTO steps (idx, step_type, status, task_details) VALUES (2, 132, 2, ?1)", [field(1, b"trajectory/task-2")])
            .unwrap();
        sink
    });
    retry(&mut run, 1, delays[0]);
    assert!(run.seen.iter().any(|e| matches!(e, ChatEvent::BackgroundTasks { tasks }
        if tasks.iter().any(|t| t.relation == BackgroundTaskRelation::Waiting))));
    run
}

#[test]
fn a_parent_status_change_during_backoff_cannot_replace_retrying() {
    let mut run = retry_with_task("CASCADE_RUN_STATUS_RUNNING", HELD);
    parent_status(run.home.path(), "CASCADE_RUN_STATUS_IDLE");
    run.driver.sync_before_disk_delta();
    let during: Vec<_> = run.events.try_iter().filter(|e| matches!(e, ChatEvent::Activity { .. })).collect();
    run.close();
    assert!(during.is_empty(), "end the RPC's activity gap before entering retry backoff: {during:?}");
}

#[test]
fn an_automatic_continuation_starts_foreground_even_with_its_started_event_hidden() {
    let mut run = retry_with_task("CASCADE_RUN_STATUS_IDLE", FAST);
    let event = run.until("the continuation's first request", |e| matches!(e, ChatEvent::Activity { .. }));
    run.close();
    let ChatEvent::Activity { activity } = event else { unreachable!() };
    assert_eq!(activity.label.as_deref(), Some("requesting"), "mark a fresh RPC before hiding its Started event");
    assert_eq!(run.count(|e| matches!(e, ChatEvent::Prompt { stage: PromptStage::Started, .. })), 1);
}
