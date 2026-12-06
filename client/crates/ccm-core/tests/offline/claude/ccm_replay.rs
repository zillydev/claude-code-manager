//! `ClaudeDriver` over `ccm-replay` playing a recording from `tests/fixtures/claude-wire/`: the live ids bound in place
//! of the recorded ones, and each flag's case (a hold, an exit, a signal, companion lines in the session file).

use std::path::{Path, PathBuf};

use ccm_core::driver::{ChatDriver, DriverInput};
use ccm_domain::backend::chat::{ChatEvent, HostPhase, PromptStage};

use super::driver::{Host, path};
use super::fixtures;
use crate::{NEVER, ended};

/// The replay of `trace` with `flags` before the driver's own arguments.
fn replay(trace: &str, flags: &[&str]) -> impl FnOnce(&Path) -> (PathBuf, Vec<String>, &Path) {
    let mut args = vec![path(&fixtures().join(format!("{trace}.jsonl")))];
    args.extend(flags.iter().map(|f| (*f).to_owned()));
    move |dir| (PathBuf::from(env!("CARGO_BIN_EXE_ccm-replay")), args, dir)
}

fn stage(events: &[ChatEvent], prompt: &ccm_domain::backend::chat::PromptId, want: PromptStage) -> bool {
    events.iter().any(|e| matches!(e, ChatEvent::Prompt { prompt: p, stage } if p == prompt && *stage == want))
}

/// A FIFO for one hold in `dir`.
fn fifo(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    let made = std::process::Command::new("mkfifo").arg(&path).status().unwrap_or_else(|e| panic!("mkfifo: {e}"));
    assert!(made.success());
    path
}

/// The writer of `release`, once the replay waits at its hold; dropping it releases the replay. Opened without
/// blocking (ENXIO until the replay opens its end), so a replay that never gets there leaves no thread behind.
fn at_hold(release: &Path) -> std::fs::File {
    use std::os::unix::fs::OpenOptionsExt;
    let mut writer = None;
    let open = || std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(release);
    let reached = ccm_core::timing::poll_until(NEVER, || {
        writer = open().ok();
        writer.is_some()
    });
    match writer {
        Some(writer) if reached => writer,
        _ => panic!("the replay never reached its hold at {}", release.display()),
    }
}

#[test]
fn a_recorded_turn_plays_under_the_live_session_and_prompt_ids() {
    let mut host = Host::start(replay("turn-reply", &[]));
    let prompt = host.send("whatever the test says", false);
    let turn = host.until("the turn's end", ended);
    assert_eq!(turn.last(), Some(&ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None }), "{turn:?}");
    assert!(stage(&turn, &prompt, PromptStage::Started), "the recorded uuid became the live prompt's: {turn:?}");
    assert!(turn.iter().any(|e| matches!(e, ChatEvent::Settled { .. })), "{turn:?}");
    let idle = host.until("the prompt completed", |e| matches!(e, ChatEvent::Prompt { stage: PromptStage::Completed, .. }));
    assert!(stage(&idle, &prompt, PromptStage::Completed));
    host.driver.close();
    assert!(host.exit().closed);
}

#[test]
fn a_hold_before_the_initialize_answer_lets_a_stop_cancel_the_unread_prompt() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let release = fifo(dir.path(), "release");
    let mut host = Host::start(replay("turn-reply", &["--hold-before", "\"request_id\":\"rec-1\"", "--release", &path(&release)]));
    let prompt = host.send("never read", false);
    let at_hold = at_hold(&release);
    host.input(DriverInput::Interrupt { for_prompts: Vec::new() });
    drop(at_hold);
    let events = host.until("the cancel", |e| matches!(e, ChatEvent::Prompt { stage: PromptStage::Cancelled, .. }));
    assert!(stage(&events, &prompt, PromptStage::Cancelled), "{events:?}");
    assert!(events.contains(&ChatEvent::Phase { phase: HostPhase::Live }), "{events:?}");
    assert!(!stage(&events, &prompt, PromptStage::Started), "the replay never read it: {events:?}");
    let next = host.send("next one", false);
    let turn = host.until("the next turn", ended);
    assert!(stage(&turn, &next, PromptStage::Started) && matches!(turn.last(), Some(ChatEvent::TurnEnded { ok: true, .. })), "{turn:?}");
}

#[test]
fn an_exit_code_before_the_result_is_a_crash_during_the_turn() {
    let mut host = Host::start(replay("turn-reply", &["--exit-code", "1", "--before", "\"type\":\"result\""]));
    host.send("anything", false);
    let exit = host.exit();
    assert!(!exit.closed && !exit.at_start && exit.during_turn, "{exit:?}");
    assert_eq!((exit.code, exit.stderr_tail), (Some(1), vec!["ccm-replay: exiting 1 on purpose".to_owned()]));
}

#[test]
fn an_exit_before_the_initialize_answer_is_an_exit_at_start() {
    let mut host = Host::start(replay("turn-reply", &["--exit-code", "1", "--before", "\"request_id\":\"rec-1\""]));
    let exit = host.exit();
    assert!(exit.at_start && !exit.closed && !exit.during_turn, "{exit:?}");
    assert_eq!(exit.code, Some(1));
}

#[test]
fn a_signal_mid_turn_kills_it_without_an_exit_code() {
    let mut host = Host::start(replay("turn-reply", &["--signal", "KILL", "--before", "\"type\":\"result\""]));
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
    let mut host = Host::start(replay("turn-reply", &["--append", &path(companion.path()), "--before", "\"type\":\"result\""]));
    host.send("anything", false);
    host.until("the turn's end", ended);
    let lines = host.session_lines();
    let title = lines.iter().find(|l| l["type"] == "custom-title").unwrap_or_else(|| panic!("{lines:?}"));
    assert_eq!(title["sessionId"].as_str(), Some(host.session().as_str()));
}

/// The driver holds its first prompt until `get_settings` answers; this trace records that request only near its end,
/// so the replay answers it on arrival from the recording rather than waiting for the prompt.
#[test]
fn a_setting_the_trace_answers_later_is_answered_at_once() {
    let mut host = Host::start(replay("interrupt-queue-model", &[]));
    let prompt = host.send("anything", false);
    let events = host.until("the prompt started", |e| matches!(e, ChatEvent::Prompt { stage: PromptStage::Started, .. }));
    assert!(stage(&events, &prompt, PromptStage::Started), "{events:?}");
    assert!(events.iter().any(|e| matches!(e, ChatEvent::Settings(_))), "get_settings was answered: {events:?}");
}

/// Each hold has a FIFO of its own, so a release written right after the first can never reach the first hold.
#[test]
fn two_holds_take_one_release_each() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (first, second) = (fifo(dir.path(), "first"), fifo(dir.path(), "second"));
    let flags = [
        "--hold-before",
        "\"request_id\":\"rec-1\"",
        "--release",
        &path(&first),
        "--hold-before",
        "\"type\":\"result\"",
        "--release",
        &path(&second),
    ];
    let mut host = Host::start(replay("turn-reply", &flags));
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
    let trace = path(&fixtures().join("turn-reply.jsonl"));
    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_ccm-replay"))
        .args([trace.as_str(), "--hold-before", "\"request_id\":\"rec-1\"", "--release", &path(&release)])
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
    let _at_hold = at_hold(&release);
    drop(stdin);
    let exited = ccm_core::timing::poll_until(NEVER, || child.try_wait().is_ok_and(|s| s.is_some()));
    if !exited {
        child.kill().ok();
    }
    assert!(exited, "the replay still waits at its hold with stdin closed");
}
