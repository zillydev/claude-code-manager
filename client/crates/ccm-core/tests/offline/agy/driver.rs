//! The driver's turn lifecycle over the stand-in: one process per test, every wait on an event.

use ccm_core::agy::steps;
use ccm_core::driver::DriverInput;
use ccm_core::process::wait_group_gone;
use ccm_domain::backend::chat::{AgyStep, BlockKind, ChatEvent, HostPhase, PromptId, PromptStage};

use super::Run;
use crate::NEVER;

fn stage(prompt: &str, stage: PromptStage) -> impl Fn(&ChatEvent) -> bool {
    move |e| matches!(e, ChatEvent::Prompt { prompt: p, stage: s } if p.0 == prompt && *s == stage)
}

fn delta(text: &'static str) -> impl Fn(&ChatEvent) -> bool {
    move |e| matches!(e, ChatEvent::Delta { text: t, .. } if t == text)
}

#[test]
fn an_echo_turn_streams_and_ends_once() {
    let mut run = Run::start();
    // Sent before the session is open: held, then written once `session/new` answers.
    run.prompt("p1", "echo hi", false);
    let ended = run.turn_ended();
    assert_eq!(ended, ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: Some("Echo: echo hi".into()) });
    let Some(ChatEvent::Info { info }) = run.seen.iter().find(|e| matches!(e, ChatEvent::Info { .. })) else { panic!("no Info") };
    assert_eq!(info.version.as_deref(), Some("1.5.22"));
    assert_eq!(info.modes, ["default", "accept-edits", "auto", "plan"]);
    assert_eq!(info.commands.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), [] as [&str; 0], "commands come after the reply");
    let session = info.session.clone().unwrap_or_else(|| panic!("session/new names the session"));
    assert_ne!(session.as_str(), super::MINTED, "agy mints its own id");
    let live = run.position("Live", |e| matches!(e, ChatEvent::Phase { phase: HostPhase::Live }));
    let started = run.position("Started", stage("p1", PromptStage::Started));
    assert!(live < started, "the prompt waits for the session");
    assert!(run.count(|e| matches!(e, ChatEvent::BlockStart { block: BlockKind::Thinking, .. })) == 1);
    run.until("Completed", stage("p1", PromptStage::Completed));
    let exit = run.close();
    assert!(exit.closed && !exit.during_turn && !exit.at_start, "{exit:?}");
    let commands = run.seen.iter().rev().find_map(|e| if let ChatEvent::Info { info } = e { Some(info.commands.clone()) } else { None });
    assert_eq!(commands.as_ref().map(Vec::len), Some(1), "available_commands_update re-sends Info");
    assert!(commands.iter().flatten().all(|c| c.builtin), "agy's list is the CLI's own: a borrowed list offers it whole");
}

#[test]
fn initialize_never_advertises_file_writes_or_a_terminal() {
    let mut run = Run::start();
    run.until("Live", |e| matches!(e, ChatEvent::Phase { phase: HostPhase::Live }));
    run.close();
    let raw = std::fs::read_to_string(run.home.path().join("stdin.jsonl")).unwrap_or_else(|e| panic!("{e}"));
    assert!(!raw.contains("\"writeTextFile\":true") && !raw.contains("\"terminal\":true"), "{raw}");
    let written = run.written();
    let caps = &written[0]["params"]["clientCapabilities"];
    assert_eq!(written[0]["method"], "initialize");
    assert_eq!(caps["fs"]["writeTextFile"], false);
    assert_eq!(caps["fs"]["readTextFile"], false);
    assert_eq!(caps["terminal"], false);
    assert_eq!(written[1]["method"], "session/new");
    assert_eq!(written[1]["params"]["mcpServers"], serde_json::json!([]));
}

#[test]
fn a_prompt_mid_turn_steers_it_and_the_turn_ends_once() {
    let mut run = Run::start();
    run.prompt("p1", "hold on", false);
    run.until("holding", delta("holding"));
    run.prompt("p2", "go on", true);
    run.until("Completed p2", stage("p2", PromptStage::Completed));
    assert_eq!(run.count(|e| matches!(e, ChatEvent::TurnEnded { .. })), 1, "{:#?}", run.seen);
    assert_eq!(run.count(stage("p2", PromptStage::Steered)), 1);
    assert_eq!(run.count(stage("p1", PromptStage::Completed)), 1);
    assert!(run.text().ends_with("steered: go on"));
    let prompts = run.written().iter().filter(|l| l["method"] == "session/prompt").count();
    assert_eq!(prompts, 2, "a steer is a second session/prompt, never a cancel");
    run.close();
}

#[test]
fn stop_sends_cancel_and_the_turn_ends_on_the_prompt_reply() {
    let mut run = Run::start();
    run.prompt("p1", "hold", false);
    let info = run.until("Info", |e| matches!(e, ChatEvent::Info { .. }));
    let ChatEvent::Info { info } = info else { panic!() };
    let db = steps::conversation_db(&steps::root_in(run.home.path()), info.session.as_ref().map_or("", |s| s.as_str()));
    run.until("holding", delta("holding"));
    run.input(DriverInput::Interrupt { for_prompts: vec![PromptId("p1".into())] });
    let ended = run.turn_ended();
    assert_eq!(ended, ChatEvent::TurnEnded { ok: true, interrupted: true, local: false, text: Some("holding".into()) });
    run.until("Cancelled", stage("p1", PromptStage::Cancelled));
    let cancel = run.written().into_iter().find(|l| l["method"] == "session/cancel").unwrap_or_else(|| panic!("no cancel"));
    assert!(cancel.get("id").is_none(), "session/cancel is a notification");
    let last = steps::steps_after(&db, None).unwrap_or_else(|e| panic!("{e}")).pop();
    assert_eq!(last.map(|s| (s.step_type, s.status)), Some((15, 6)), "the canceled planner row");
    run.close();
}

#[test]
fn an_upstream_error_ends_the_turn_as_end_turn_and_the_step_reader_finds_it() {
    let mut run = Run::start();
    let ChatEvent::Info { info } = run.until("Info", |e| matches!(e, ChatEvent::Info { .. })) else { panic!() };
    let session = info.session.unwrap_or_else(|| panic!("no session"));
    let db = steps::conversation_db(&steps::root_in(run.home.path()), session.as_str());
    let baseline = steps::baseline(&db).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(baseline, None, "a new session has no steps");
    run.prompt("p1", "echo first", false);
    run.turn_ended();
    let baseline = steps::baseline(&db).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(baseline, Some(1));
    run.prompt("p2", "fail now", false);
    let ended = run.turn_ended();
    assert!(matches!(ended, ChatEvent::TurnEnded { ok: true, .. }), "agy says end_turn: {ended:?}");
    let rows = steps::steps_after(&db, baseline).unwrap_or_else(|e| panic!("{e}"));
    let shape: Vec<_> = rows.iter().map(|s| (s.idx, s.step_type, s.status)).collect();
    assert_eq!(shape, [(2, 14, 3), (3, 15, 7), (4, AgyStep::ERROR_MESSAGE, 3)]);
    assert_eq!(rows[1].error.as_deref(), Some("API error (attempt 1): stream idle timeout"));
    assert_eq!(rows[2].error.as_deref(), Some("RESOURCE_EXHAUSTED: quota exceeded"));
    run.close();
}

#[test]
fn work_that_outlives_the_turn_is_detached_until_usage_update() {
    let mut run = Run::start();
    run.prompt("p1", "bg", false);
    run.until("detached end", |e| matches!(e, ChatEvent::Detached { active: false }));
    let ended = run.position("TurnEnded", |e| matches!(e, ChatEvent::TurnEnded { .. }));
    let on = run.position("Detached on", |e| matches!(e, ChatEvent::Detached { active: true }));
    let done = run.position("ToolDone", |e| matches!(e, ChatEvent::ToolDone { tool_id, is_error: false } if tool_id == "call_bg"));
    assert!(ended < on && on < done, "{:#?}", run.seen);
    assert_eq!(run.count(|e| matches!(e, ChatEvent::BlockStart { tool_id: Some(id), .. } if id == "call_bg")), 1);
    assert!(run.text().ends_with("background done"));
    run.close();
}

#[test]
fn a_crash_mid_turn_is_an_exit_during_the_turn() {
    let mut run = Run::start();
    run.prompt("p1", "crash", false);
    let ChatEvent::Exit { exit } = run.until("Exit", |e| matches!(e, ChatEvent::Exit { .. })) else { panic!() };
    assert_eq!((exit.code, exit.closed, exit.during_turn, exit.at_start), (Some(3), false, true, false), "{exit:?}");
    assert_eq!(exit.stderr_tail, ["fake-agy-acp: crashing on purpose"]);
    assert_eq!(run.text(), "about to");
    assert_eq!(run.driver.pgid(), None);
    assert!(run.driver.input(DriverInput::Interrupt { for_prompts: Vec::new() }).is_err(), "nothing is written after the exit");
}

#[test]
fn close_ends_the_whole_group_with_a_grandchild_that_ignores_sigterm() {
    let mut run = Run::start();
    run.prompt("p1", "spawn", false);
    run.turn_ended();
    let pid: i32 = run.text().trim_start_matches("grandchild ").parse().unwrap_or_else(|e| panic!("{e}: {}", run.text()));
    let pgid = run.driver.pgid().unwrap_or_else(|| panic!("running"));
    // SAFETY: getpgid(2) reads no memory of ours.
    assert_eq!(unsafe { libc::getpgid(pid) }, pgid, "the grandchild shares the CLI's group");
    let exit = run.close();
    assert!(exit.closed && !exit.during_turn);
    assert!(wait_group_gone(pgid, NEVER), "process group {pgid} still has members");
}

#[test]
fn a_session_that_cannot_be_resumed_exits_at_start() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mut run = Run::start_with(home, true);
    run.prompt("p1", "echo", false);
    let ChatEvent::Exit { exit } = run.until("Exit", |e| matches!(e, ChatEvent::Exit { .. })) else { panic!() };
    assert!(exit.at_start && !exit.closed, "{exit:?}");
    let failure = run.seen.iter().find_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure.clone()) } else { None });
    assert!(failure.is_some_and(|f| f.kind == "session_start" && f.message.contains("Failed to read session")));
    let written = run.written();
    assert_eq!(written[1]["method"], "session/resume", "never session/load");
    assert_eq!(written[1]["params"]["sessionId"], super::MINTED);
}

#[test]
fn file_and_terminal_requests_from_agy_are_refused() {
    let mut run = Run::start();
    run.prompt("p1", "fs", false);
    run.turn_ended();
    assert_eq!(run.text(), "fs refused -32601");
    run.close();
}

#[test]
fn the_claude_bypass_flag_never_reaches_agy() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let bypass = ("CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS".to_string(), "1".to_string());
    let mut run = Run::launch(home, |spec| spec.env.push(bypass));
    run.prompt("p1", "env", false);
    run.turn_ended();
    assert_eq!(run.text(), "bypass unset");
    run.close();
}

#[test]
fn close_ends_a_cli_that_stops_reading_its_stdin() {
    let mut run = Run::start();
    run.prompt("p1", "deaf", false);
    run.until("deaf", delta("deaf"));
    let pgid = run.driver.pgid().unwrap_or_else(|| panic!("running"));
    // Closing stdin alone never ends it: only the group's SIGTERM does.
    let exit = run.close();
    assert!(exit.closed && exit.during_turn && !exit.at_start, "{exit:?}");
    assert!(wait_group_gone(pgid, NEVER), "process group {pgid} still has members");
}

#[test]
fn exit_comes_after_every_line_left_in_the_pipe() {
    let mut run = Run::start();
    run.prompt("p1", "flood", false);
    let ChatEvent::Exit { exit } = run.until("Exit", |e| matches!(e, ChatEvent::Exit { .. })) else { panic!() };
    assert_eq!((exit.code, exit.during_turn), (Some(5), true), "{exit:?}");
    assert_eq!(run.text().len(), 3000, "every chunk the CLI wrote before exiting is reported before Exit");
}

#[test]
fn a_line_that_is_not_utf8_is_read_lossily_and_the_pipes_stay_open() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let script = r#"printf 'before\nbad \377 byte\nafter\n' >&2
printf 'junk \377\n{"jsonrpc":"2.0","id":1,"error":{"code":-1,"message":"read past the junk"}}\n'
exit 3"#;
    let mut run = super::Run::launch(home, |spec| {
        spec.program = "/bin/sh".into();
        spec.program_args = vec!["-c".into(), script.into()];
    });
    run.until(
        "the reply after the junk line",
        |e| matches!(e, ChatEvent::Failure { failure } if failure.message.contains("past the junk")),
    );
    let ChatEvent::Exit { exit } = run.until("Exit", |e| matches!(e, ChatEvent::Exit { .. })) else { panic!("not an Exit") };
    assert_eq!(exit.stderr_tail, ["before", "bad \u{FFFD} byte", "after"], "every stderr line, the bad bytes replaced");
}
