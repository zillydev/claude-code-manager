//! The driver's turn lifecycle over `ccm-replay` and the process faults around it: one process per test, every wait on
//! an event.

use ccm_core::claude::SKIP_PERMISSIONS_ENV;
use ccm_core::driver::DriverInput;
use ccm_core::process::wait_group_gone;
use ccm_domain::backend::chat::{ChatEvent, HostPhase, PromptId, PromptStage};
use ccm_domain::backend::request::RequestAnswer;

use super::Run;
use crate::NEVER;
use crate::cli::{agy_trace, replay};

fn stage(prompt: &str, stage: PromptStage) -> impl Fn(&ChatEvent) -> bool {
    move |e| matches!(e, ChatEvent::Prompt { prompt: p, stage: s } if p.0 == prompt && *s == stage)
}

fn delta(e: &ChatEvent) -> bool {
    matches!(e, ChatEvent::Delta { .. })
}

fn turn_ends(run: &Run) -> usize {
    run.count(|e| matches!(e, ChatEvent::TurnEnded { .. }))
}

/// A database at `at` holding a user step per `words`, from idx 0, for a replay's `--append`.
fn user_steps(at: &std::path::Path, words: &[&str]) -> String {
    let db = rusqlite::Connection::open(at).unwrap_or_else(|e| panic!("{e}"));
    let schema = "CREATE TABLE steps (idx integer PRIMARY KEY, step_type integer, status integer, error_details blob, step_payload blob)";
    db.execute(schema, []).unwrap_or_else(|e| panic!("{e}"));
    for (idx, words) in words.iter().enumerate() {
        let payload = crate::field(19, &crate::field(2, words.as_bytes()));
        let insert = "INSERT INTO steps (idx, step_type, status, step_payload) VALUES (?1, 14, 3, ?2)";
        db.execute(insert, rusqlite::params![idx, payload]).unwrap_or_else(|e| panic!("{e}"));
    }
    crate::cli::path(at)
}

/// `acp-session` from its first prompt to its last: a reply, a permission, a steer and a Stop, each through the driver.
/// The steer's user step lands as agy writes one, once the reply it steered ends (its `usage_update`).
#[test]
fn the_recorded_session_plays_turn_by_turn_through_the_driver() {
    let rows = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let steps = user_steps(&rows.path().join("steer.db"), &["count to 60", "steer"]);
    let mut run = Run::replay("acp-session", &["--append", &steps, "--before", "\"used\":10370"]);
    // Sent before the session is open: held, then written once `session/new` answers.
    run.prompt("p1", "reply ok", false);
    let ended = run.turn_ended();
    assert_eq!(ended, ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: Some("ok".into()) });
    let Some(ChatEvent::Info { info }) = run.seen.iter().find(|e| matches!(e, ChatEvent::Info { .. })) else { panic!("no Info") };
    assert_eq!(
        (info.version.as_deref(), info.modes.as_slice()),
        (Some("1.5.22"), ["default", "accept-edits", "auto", "plan"].map(String::from).as_slice())
    );
    assert_ne!(info.session.as_ref().map(|s| s.as_str()), Some(super::MINTED), "agy mints its own id");
    let live = run.position("Live", |e| matches!(e, ChatEvent::Phase { phase: HostPhase::Live }));
    let started = run.position("Started", stage("p1", PromptStage::Started));
    assert!(live < started, "the prompt waits for the session");
    run.until("Completed", stage("p1", PromptStage::Completed));

    run.prompt("p2", "echo hi", false);
    let ChatEvent::Request { card } = run.until("the permission", |e| matches!(e, ChatEvent::Request { .. })) else { unreachable!() };
    run.input(DriverInput::Answer { card, answer: RequestAnswer::Permit { option: "allow".into(), reason: None } });
    assert_eq!(run.turn_ended(), ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: Some("hi".into()) });
    let reply = run.written_until("the permission's reply", |l| l["id"] == "1" && l.get("result").is_some());
    let reply = reply.iter().find(|l| l["id"] == "1" && l.get("result").is_some()).map(|l| l["result"].clone());
    assert_eq!(reply, Some(serde_json::json!({"outcome": {"outcome": "selected", "optionId": "allow"}})));

    run.prompt("p3", "ask", false);
    run.turn_ended();

    run.prompt("p4", "count to 60", false);
    run.until("Started p4", stage("p4", PromptStage::Started));
    run.until("half a reply", delta);
    run.prompt("p5", "steer", true);
    run.until("Steering p5", stage("p5", PromptStage::Steering));
    run.until("Completed p5", stage("p5", PromptStage::Completed));
    assert_eq!(turn_ends(&run), 4, "the steer joins p4's turn: {:#?}", run.seen);
    assert_eq!((run.count(stage("p5", PromptStage::Steered)), run.count(stage("p4", PromptStage::Completed))), (1, 1));
    assert!(run.text().ends_with("steered"), "{}", run.text());
    // The rest of the steered reply streams above the steer; its own reply opens a block below it.
    let steered = run.position("Steered p5", stage("p5", PromptStage::Steered));
    let said = |text: &'static str| move |e: &ChatEvent| matches!(e, ChatEvent::Delta { text: t, .. } if t.contains(text));
    assert!(run.position("the steered reply's rest", said("Fruit")) < steered);
    assert!(steered < run.position("the steer's reply", said("\n\nsteered")));

    run.prompt("p6", "count to 300", false);
    run.until("Started p6", stage("p6", PromptStage::Started));
    run.until("half a reply", delta);
    run.input(DriverInput::Interrupt { for_prompts: vec![PromptId("p6".into())], cancel_steers: false, hold_queue: false });
    let ended = run.turn_ended();
    assert!(matches!(ended, ChatEvent::TurnEnded { ok: true, interrupted: true, .. }), "{ended:?}");
    run.until("Cancelled", stage("p6", PromptStage::Cancelled));
    let written = run.written_until("the cancel", |l| l["method"] == "session/cancel");
    let methods: Vec<&str> =
        written.iter().filter_map(|l| l["method"].as_str()).filter(|m| m.starts_with("session/") && *m != "session/new").collect();
    assert_eq!(methods, [["session/prompt"; 6].as_slice(), &["session/cancel"]].concat(), "a steer is a session/prompt, never a cancel");
    let cancel = written.iter().find(|l| l["method"] == "session/cancel").unwrap_or_else(|| panic!("no cancel"));
    assert!(cancel.get("id").is_none(), "session/cancel is a notification");
    let exit = run.close();
    assert!(exit.closed && !exit.during_turn && !exit.at_start, "{exit:?}");
}

#[test]
fn initialize_never_advertises_file_writes_or_a_terminal() {
    let mut run = Run::start();
    run.until("Live", |e| matches!(e, ChatEvent::Phase { phase: HostPhase::Live }));
    let written = run.written_until("session/new", |l| l["method"] == "session/new");
    run.close();
    let caps = &written[0]["params"]["clientCapabilities"];
    assert_eq!(written[0]["method"], "initialize");
    assert_eq!(caps["fs"]["writeTextFile"], false);
    assert_eq!(caps["fs"]["readTextFile"], false);
    assert_eq!(caps["terminal"], false);
    assert_eq!(written[1]["method"], "session/new");
    assert_eq!(written[1]["params"]["mcpServers"], serde_json::json!([]));
}

#[test]
fn a_crash_mid_turn_is_an_exit_during_the_turn() {
    let mut run = Run::replay("acp-session", &["--exit-code", "3", "--before", "\"stopReason\""]);
    run.prompt("p1", "reply ok", false);
    let ChatEvent::Exit { exit } = run.until("Exit", |e| matches!(e, ChatEvent::Exit { .. })) else { panic!() };
    assert_eq!((exit.code, exit.closed, exit.during_turn, exit.at_start), (Some(3), false, true, false), "{exit:?}");
    assert_eq!(exit.stderr_tail, ["ccm-replay: exiting 3 on purpose"]);
    assert_eq!(run.text(), "ok", "every line written before the exit is reported before it");
    assert_eq!(run.driver.pgid(), None);
    assert!(
        run.driver.input(DriverInput::Interrupt { for_prompts: Vec::new(), cancel_steers: false, hold_queue: false }).is_err(),
        "nothing is written after the exit"
    );
}

#[test]
fn close_ends_the_whole_group_with_a_grandchild_that_ignores_sigterm() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let pidfile = home.path().join("grandchild");
    let wrapper = "(trap '' TERM; exec tail -f /dev/null) </dev/null >/dev/null 2>&1 & echo $! > \"$HOME/grandchild\"; exec \"$0\" \"$@\"";
    let mut run = Run::launch(home, |spec| {
        spec.program = "/bin/sh".into();
        spec.program_args = vec!["-c".into(), wrapper.into(), replay().into(), agy_trace("acp-session")];
    });
    run.until("Live", |e| matches!(e, ChatEvent::Phase { phase: HostPhase::Live }));
    let pid: i32 = std::fs::read_to_string(&pidfile).ok().and_then(|p| p.trim().parse().ok()).unwrap_or_else(|| panic!("no pid"));
    let pgid = run.driver.pgid().unwrap_or_else(|| panic!("running"));
    // SAFETY: getpgid(2) reads no memory of ours.
    assert_eq!(unsafe { libc::getpgid(pid) }, pgid, "the grandchild shares the CLI's group");
    let exit = run.close();
    assert!(exit.closed && !exit.during_turn);
    assert!(wait_group_gone(pgid, NEVER), "process group {pgid} still has members");
}

/// agy refuses to resume a session it never wrote: the start fails, and the driver ends the CLI, which keeps running.
#[test]
fn a_session_that_cannot_be_resumed_exits_at_start() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let resumed = home.path().join("resume.json");
    let refuse = r#"read l; echo '{"jsonrpc":"2.0","id":1,"result":{"agentInfo":{"version":"1.5.22"}}}'
read l; echo "$l" > "$HOME/resume.json"
echo '{"jsonrpc":"2.0","id":2,"error":{"code":-32603,"message":"Failed to read session"}}'
exec tail -f /dev/null"#;
    let mut run = Run::launch(home, |spec| {
        spec.resume = true;
        spec.program = "/bin/sh".into();
        spec.program_args = vec!["-c".into(), refuse.into()];
    });
    run.prompt("p1", "anything", false);
    let ChatEvent::Exit { exit } = run.until("Exit", |e| matches!(e, ChatEvent::Exit { .. })) else { panic!() };
    assert!(exit.at_start && !exit.closed, "{exit:?}");
    let failure = run.seen.iter().find_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure.clone()) } else { None });
    assert!(failure.is_some_and(|f| f.kind == "session_start" && f.message.contains("Failed to read session")), "{:#?}", run.seen);
    let line: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&resumed).unwrap_or_default()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((&line["method"], &line["params"]["sessionId"]), (&serde_json::json!("session/resume"), &serde_json::json!(super::MINTED)));
}

#[test]
fn the_claude_bypass_flag_never_reaches_agy() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let env = home.path().join("env");
    let bypass = (SKIP_PERMISSIONS_ENV.to_string(), "1".to_string());
    let mut run = Run::launch(home, |spec| {
        spec.env.push(bypass);
        spec.program = "/bin/sh".into();
        spec.program_args = vec!["-c".into(), "env > \"$HOME/env\"; exec \"$0\" \"$@\"".into(), replay().into(), agy_trace("acp-session")];
    });
    run.until("Live", |e| matches!(e, ChatEvent::Phase { phase: HostPhase::Live }));
    let seen = std::fs::read_to_string(&env).unwrap_or_else(|e| panic!("{e}"));
    assert!(seen.contains("HOME=") && !seen.contains(SKIP_PERMISSIONS_ENV), "{seen}");
    run.close();
}

/// A CLI that stops reading its stdin mid-turn: the replay is fed only up to the first prompt, then the group's `tail`
/// holds the pipe and never reads it. A 1 MiB steer fills the pipe; closing stdin never ends the CLI, only the group's
/// SIGTERM does.
#[test]
fn close_ends_a_cli_that_stops_reading_its_stdin() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let release = crate::cli::fifo(home.path(), "never");
    let (trace, release) = (agy_trace("acp-session"), release.display());
    let deaf = format!(
        "while read l; do printf '%s\\n' \"$l\"; case $l in *'\"session/prompt\"'*) break;; esac; done | \
         \"$0\" '{trace}' --hold-before '\"stopReason\"' --release '{release}' \"$@\"\nexec tail -f /dev/null"
    );
    let mut run = Run::launch(home, |spec| {
        spec.program = "/bin/sh".into();
        spec.program_args = vec!["-c".into(), deaf, replay().into()];
    });
    run.prompt("p1", "reply ok", false);
    run.until("ok", |e| matches!(e, ChatEvent::Delta { text, .. } if text == "ok"));
    run.prompt("p2", &"x".repeat(1 << 20), true);
    let pgid = run.driver.pgid().unwrap_or_else(|| panic!("running"));
    let exit = run.close();
    assert!(exit.closed && exit.during_turn && !exit.at_start, "{exit:?}");
    assert!(wait_group_gone(pgid, NEVER), "process group {pgid} still has members");
}

/// 3000 one-character chunks, then exit 5 at once: the CLI's last lines are still in the pipe when it exits.
#[test]
fn exit_comes_after_every_line_left_in_the_pipe() {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let update = r#"{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"x"}}"#;
    let chunk = format!(r#"{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s-1","update":{update}}}}}"#);
    let flood = format!(
        "read l; echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"agentInfo\":{{\"version\":\"1.5.22\"}}}}}}'\n\
         read l; echo '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"sessionId\":\"s-1\"}}}}'\n\
         while read l; do case $l in *'\"session/prompt\"'*) break;; esac; done\n\
         yes '{chunk}' | head -n 3000\nexit 5"
    );
    let mut run = Run::launch(home, |spec| {
        spec.program = "/bin/sh".into();
        spec.program_args = vec!["-c".into(), flood];
    });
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
