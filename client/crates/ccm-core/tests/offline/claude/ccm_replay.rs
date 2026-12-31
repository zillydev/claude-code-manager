//! `ClaudeDriver` over each of `ccm-replay`'s flags: a hold, an exit, a signal, companion lines in the session file and
//! the stdin log, and a setting the trace answers later.

use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Barrier};

use ccm_core::driver::{ChatDriver, DriverError, DriverInput};
use ccm_domain::backend::chat::{ChatEvent, HostPhase, PromptStage};

use super::driver::{Host, stage};
use crate::cli::replay_copy::{copy_of, copy_opened};
use crate::cli::{at_hold, claude_trace, fifo, hold, logged_until, path, replay, script};
use crate::{NEVER, ended};

const INIT_ANSWER: &str = "\"request_id\":\"rec-1\"";
const RESULT: &str = "\"type\":\"result\"";

fn flags(flags: &[&str]) -> Vec<String> {
    flags.iter().map(|f| (*f).to_owned()).collect()
}

/// A Stop before Claude answers `initialize` cancels the prompt the driver still holds, which Claude never reads.
#[test]
fn a_hold_before_the_initialize_answer_lets_a_stop_cancel_the_unread_prompt() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let release = fifo(dir.path(), "release");
    let mut host = Host::replay("turn-reply", &hold(INIT_ANSWER, &release));
    let prompt = host.send("never read", false);
    let held = at_hold(&release);
    host.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false });
    drop(held);
    let events = host.until("the cancel", stage(&prompt, PromptStage::Cancelled));
    assert!(events.contains(&ChatEvent::Phase { phase: HostPhase::Live }), "{events:?}");
    assert!(!events.iter().any(stage(&prompt, PromptStage::Started)), "the replay never read it: {events:?}");
    let next = host.send("next one", false);
    let turn = host.until("the next turn", ended);
    assert!(
        turn.iter().any(stage(&next, PromptStage::Started)) && matches!(turn.last(), Some(ChatEvent::TurnEnded { ok: true, .. })),
        "{turn:?}"
    );
}

#[test]
fn an_exit_code_before_the_result_is_a_crash_during_the_turn() {
    let mut host = Host::replay("turn-reply", &flags(&["--exit-code", "1", "--before", RESULT]));
    host.send("anything", false);
    let exit = host.exit();
    assert!(!exit.closed && !exit.at_start && exit.during_turn, "{exit:?}");
    assert_eq!((exit.code, exit.stderr_tail), (Some(1), vec!["ccm-replay: exiting 1 on purpose".to_owned()]));
    assert_eq!(host.driver.input(DriverInput::SetMode { mode: "plan".into() }), Err(DriverError::Gone));
}

#[test]
fn an_exit_before_the_initialize_answer_is_an_exit_at_start() {
    let mut host = Host::replay("turn-reply", &flags(&["--exit-code", "1", "--before", INIT_ANSWER]));
    let exit = host.exit();
    assert!(exit.at_start && !exit.closed && !exit.during_turn, "{exit:?}");
    assert_eq!((exit.code, exit.stderr_tail), (Some(1), vec!["ccm-replay: exiting 1 on purpose".to_owned()]));
}

#[test]
fn a_signal_mid_turn_kills_it_without_an_exit_code() {
    let mut host = Host::replay("turn-reply", &flags(&["--signal", "KILL", "--before", RESULT]));
    host.send("anything", false);
    let exit = host.exit();
    assert!(exit.during_turn && !exit.closed, "{exit:?}");
    assert_eq!(exit.code, None, "{exit:?}");
}

/// Placed before the result line, the lines are on disk before the turn can end.
#[test]
fn appended_lines_land_in_the_session_file_under_the_live_session_id() {
    let recorded = super::recording("turn-reply").session();
    let companion = tempfile::NamedTempFile::new().unwrap_or_else(|e| panic!("{e}"));
    let line = format!(r#"{{"type":"custom-title","customTitle":"Appended by the replay","sessionId":"{recorded}"}}"#);
    std::fs::write(companion.path(), line + "\n").unwrap_or_else(|e| panic!("{e}"));
    let mut host = Host::replay("turn-reply", &flags(&["--append", &path(companion.path()), "--before", RESULT]));
    host.send("anything", false);
    host.until("the turn's end", ended);
    let lines = host.session_lines();
    let title = lines.iter().find(|l| l["type"] == "custom-title").unwrap_or_else(|| panic!("{lines:?}"));
    assert_eq!(title["sessionId"].as_str(), Some(host.session().as_str()));
}

#[test]
fn the_log_keeps_every_stdin_line_in_the_order_it_was_read() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let log = dir.path().join("stdin.jsonl");
    let mut host = Host::replay("turn-reply", &flags(&["--log", &path(&log)]));
    host.send("anything", false);
    host.until("the turn's end", ended);
    let lines = logged_until(&log, "the prompt", |l| l["type"] == "user");
    let kinds: Vec<_> = lines.iter().map(|l| l["request"]["subtype"].as_str().unwrap_or(l["type"].as_str().unwrap_or_default())).collect();
    assert_eq!(kinds[..3], ["initialize", "get_settings", "user"], "{lines:#?}");
}

#[test]
fn replays_sharing_a_log_never_write_inside_each_others_lines() {
    const CLIS: usize = 4;
    const LINES: usize = 2_000;
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let log = dir.path().join("stdin.log");
    let said = |who: usize| (0..LINES).map(|n| format!("{who}:{n}")).collect::<Vec<_>>();
    let spawned = |_| {
        std::process::Command::new(replay())
            .args([claude_trace("turn-reply"), "--log".into(), path(&log)])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("{e}"))
    };
    let clis: Vec<_> = (0..CLIS).map(spawned).collect();
    // All run before any is fed, so their writes meet in the log.
    let start = Arc::new(Barrier::new(CLIS));
    let feed = |(who, mut cli): (usize, std::process::Child)| {
        let (start, lines) = (Arc::clone(&start), said(who).join("\n") + "\n");
        std::thread::spawn(move || {
            let mut stdin = cli.stdin.take().unwrap_or_else(|| panic!("no stdin"));
            start.wait();
            std::io::Write::write_all(&mut stdin, lines.as_bytes()).unwrap_or_else(|e| panic!("{e}"));
            drop(stdin);
            cli.wait().unwrap_or_else(|e| panic!("{e}"))
        })
    };
    let runs: Vec<_> = clis.into_iter().enumerate().map(feed).collect();
    assert!(runs.into_iter().all(|run| run.join().is_ok()), "every replay read all it was sent");
    let logged = std::fs::read_to_string(&log).unwrap_or_else(|e| panic!("{e}"));
    for who in 0..CLIS {
        let from = |l: &&str| l.starts_with(&format!("{who}:"));
        assert_eq!(logged.lines().filter(from).collect::<Vec<_>>(), said(who), "every line of {who}'s whole and in order");
    }
}

/// The driver holds its first prompt until `get_settings` answers; this trace records that request only near its end,
/// so the replay answers it on arrival from the recording rather than waiting for the prompt.
#[test]
fn a_setting_the_trace_answers_later_is_answered_at_once() {
    let mut host = Host::replay("interrupt-queue-model", &[]);
    let prompt = host.send("anything", false);
    let events = host.until("the prompt started", |e| matches!(e, ChatEvent::Prompt { stage: PromptStage::Started, .. }));
    assert!(events.iter().any(stage(&prompt, PromptStage::Started)), "{events:?}");
    assert!(events.iter().any(|e| matches!(e, ChatEvent::Settings(_))), "get_settings was answered: {events:?}");
}

/// Each hold has a FIFO of its own, so a release written right after the first can never reach the first hold.
#[test]
fn two_holds_take_one_release_each() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (first, second) = (fifo(dir.path(), "first"), fifo(dir.path(), "second"));
    let mut host = Host::replay("turn-reply", &[hold(INIT_ANSWER, &first), hold(RESULT, &second)].concat());
    host.send("anything", false);
    drop(at_hold(&first));
    let held = at_hold(&second);
    assert!(!host.seen_any(ended), "the turn waits at the second hold");
    drop(held);
    host.until("the turn's end", ended);
}

/// A replay waiting at a hold ends when its stdin closes, as a CLI does, so a test never has to kill it.
#[test]
fn closing_stdin_at_a_hold_ends_the_replay() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let release = fifo(dir.path(), "release");
    let mut child = std::process::Command::new(replay())
        .arg(claude_trace("turn-reply"))
        .args(hold(INIT_ANSWER, &release))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("ccm-replay: {e}"));
    let mut stdin = child.stdin.take().unwrap_or_else(|| panic!("no stdin"));
    std::io::Write::write_all(
        &mut stdin,
        b"{\"type\":\"control_request\",\"request_id\":\"live-1\",\"request\":{\"subtype\":\"initialize\"}}\n",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let _held = at_hold(&release);
    drop(stdin);
    let exited = ccm_core::timing::poll_until(NEVER, || child.try_wait().is_ok_and(|s| s.is_some()));
    if !exited {
        child.kill().ok();
    }
    assert!(exited, "the replay still waits at its hold with stdin closed");
}

/// Cargo replaces the built `ccm-replay` while tests run, even with nothing to compile (`shared/replay_copy.rs`).
#[test]
fn a_cli_starts_while_cargo_has_the_built_replay_out_of_place() {
    let target_tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    assert!(Path::new(replay()).starts_with(target_tmp), "start CLIs from cli::replay()'s copy, not from {}", replay());
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (built, copies) = (dir.path().join("ccm-replay"), dir.path().join("copies"));
    let put_in_place_after_a_miss = || {
        let opened = File::open(&built);
        if opened.is_err() {
            script(&built, "exit 7");
        }
        opened
    };
    let copy = copy_opened(put_in_place_after_a_miss, &copies);
    assert_eq!(copy_of(&built, &copies), copy, "one copy a build");
    std::fs::remove_file(&built).unwrap_or_else(|e| panic!("{e}"));
    let status = std::process::Command::new(&copy).status().unwrap_or_else(|e| panic!("{}: {e}", copy.display()));
    assert_eq!(status.code(), Some(7));
}
