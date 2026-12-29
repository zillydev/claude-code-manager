//! `ClaudeDriver` over `ccm-replay` playing what Claude Code 2.1.332 recorded (`tests/fixtures/claude-wire/`) on a temp
//! `CLAUDE_CONFIG_DIR` sandbox. Every step waits on the event that says it happened, never on a clock: a recorded turn
//! waits mid-reply for the stdin line its recording read next, an interrupt or an answer.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use ccm_core::claude::ClaudeDriver;
use ccm_core::driver::{ChatDriver, DriverError, DriverFactory, DriverInput, DriverSpec, Placement, TitleHint};
use ccm_core::hosts::{Clis, wall_clock};
use ccm_core::process::wait_group_gone;
use ccm_core::timing::poll_until;
use ccm_domain::backend::chat::{ChatEvent, HostExit, HostPhase, PromptId, PromptStage, RunState};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody};
use ccm_domain::{Provider, SessionId};
use serde_json::json;

use crate::cli::{claude_trace, logged, logged_until, path, replay};
use crate::{NEVER, ended};

/// A fresh session's spec for a replay of `turn-reply` in `dir`: `config/` its `CLAUDE_CONFIG_DIR`, `work/` its folder.
pub(super) fn sandbox_spec(dir: &Path) -> DriverSpec {
    let (config, work) = (dir.join("config"), dir.join("work"));
    for d in [&config, &work] {
        std::fs::create_dir_all(d).unwrap_or_else(|e| panic!("{}: {e}", d.display()));
    }
    DriverSpec {
        session: SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap_or_else(|e| panic!("{e}")),
        cwd: work,
        moved: false,
        resume: false,
        program: PathBuf::from(replay()),
        program_args: vec![claude_trace("turn-reply")],
        env: vec![("CLAUDE_CONFIG_DIR".into(), path(&config))],
        env_remove: vec!["CLAUDE_CODE_ENTRYPOINT".into()],
        model: None,
        effort: None,
        mode: None,
        ultracode: None,
        fast: None,
        title: Some(TitleHint::default()),
        permissions: Default::default(),
        start_service: false,
        returned: Vec::new(),
    }
}

/// A driver and what its sink heard. Fields drop in order: the CLI's group goes before its sandbox is deleted.
pub(super) struct Host {
    pub(super) driver: ClaudeDriver,
    events: Receiver<ChatEvent>,
    seen: Vec<ChatEvent>,
    session: SessionId,
    config: PathBuf,
    _dir: tempfile::TempDir,
}

impl Host {
    /// A replay of `trace` with `flags`, started fresh on a new session in a sandbox of its own.
    pub(super) fn replay(trace: &str, flags: &[String]) -> Host {
        Host::replay_with(trace, flags, |_| {})
    }

    /// As `replay`, with `edit` changing the spec last.
    pub(super) fn replay_with(trace: &str, flags: &[String], edit: impl FnOnce(&mut DriverSpec)) -> Host {
        let args: Vec<String> = std::iter::once(claude_trace(trace)).chain(flags.iter().cloned()).collect();
        Host::start_with(|_| (PathBuf::from(replay()), args), edit)
    }

    /// `command` gets the temp dir and gives the program and the args before the driver's own.
    pub(super) fn start(command: impl FnOnce(&Path) -> (PathBuf, Vec<String>)) -> Host {
        Host::start_with(command, |_| {})
    }

    /// As `start`, with `edit` changing the spec last.
    pub(super) fn start_with(command: impl FnOnce(&Path) -> (PathBuf, Vec<String>), edit: impl FnOnce(&mut DriverSpec)) -> Host {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
        let config = dir.path().join("config");
        let (program, program_args) = command(dir.path());
        let mut spec = DriverSpec { program, program_args, ..sandbox_spec(dir.path()) };
        edit(&mut spec);
        let session = spec.session.clone();
        let (tx, events) = mpsc::channel();
        let sink = Arc::new(move |e: ChatEvent| drop(tx.send(e)));
        let driver = ClaudeDriver::start_on(spec, sink, wall_clock()).unwrap_or_else(|e| panic!("start: {e}"));
        Host { driver, events, seen: Vec::new(), session, config, _dir: dir }
    }

    /// Whether any event heard so far, or queued now, is one `pred` accepts.
    pub(super) fn seen_any(&mut self, pred: impl Fn(&ChatEvent) -> bool) -> bool {
        self.seen.extend(self.events.try_iter());
        self.seen.iter().any(pred)
    }

    pub(super) fn session(&self) -> &SessionId {
        &self.session
    }

    /// The session's lines in `CLAUDE_CONFIG_DIR/projects/*/<id>.jsonl`, none before the CLI writes it.
    pub(super) fn session_lines(&self) -> Vec<serde_json::Value> {
        let projects = std::fs::read_dir(self.config.join("projects")).into_iter().flatten().filter_map(Result::ok);
        let file = projects.map(|d| d.path().join(format!("{}.jsonl", self.session))).find(|p| p.is_file());
        let text = file.and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    /// Every event up to and including the first that `done` accepts.
    pub(super) fn until(&mut self, what: &str, done: impl Fn(&ChatEvent) -> bool) -> Vec<ChatEvent> {
        let mut got = Vec::new();
        loop {
            let Ok(event) = self.events.recv_timeout(NEVER) else { panic!("no {what}; heard {:?} then {got:?}", self.seen) };
            self.seen.push(event.clone());
            let last = done(&event);
            got.push(event);
            if last {
                return got;
            }
        }
    }

    pub(super) fn send(&mut self, text: &str, behind: bool) -> PromptId {
        let prompt = PromptId(uuid::Uuid::new_v4().to_string());
        let place = if behind { Placement::Steer } else { Placement::Turn };
        let input = DriverInput::Prompt { prompt: prompt.clone(), text: text.into(), images: Vec::new(), place };
        self.driver.input(input).unwrap_or_else(|e| panic!("send {text:?}: {e}"));
        prompt
    }

    pub(super) fn input(&mut self, input: DriverInput) {
        self.driver.input(input).unwrap_or_else(|e| panic!("{e}"));
    }

    pub(super) fn exit(&mut self) -> HostExit {
        let events = self.until("exit", |e| matches!(e, ChatEvent::Exit { .. }));
        let Some(ChatEvent::Exit { exit }) = events.last() else { panic!("{events:?}") };
        exit.clone()
    }
}

pub(super) fn stage(prompt: &PromptId, stage: PromptStage) -> impl Fn(&ChatEvent) -> bool {
    move |e| matches!(e, ChatEvent::Prompt { prompt: p, stage: s } if p == prompt && *s == stage)
}

fn text(events: &[ChatEvent]) -> String {
    events.iter().filter_map(|e| if let ChatEvent::Delta { text, .. } = e { Some(text.as_str()) } else { None }).collect()
}

#[test]
fn a_recorded_turn_streams_settles_and_ends_under_the_live_ids() {
    let mut host = Host::replay("turn-reply", &[]);
    let prompt = host.send("whatever the test says", false);
    let turn = host.until("the turn's end", ended);
    let at = |want: &dyn Fn(&ChatEvent) -> bool| turn.iter().position(want);
    let live = at(&|e| matches!(e, ChatEvent::Phase { phase: HostPhase::Live }));
    let started = at(&stage(&prompt, PromptStage::Started));
    let settled = at(&|e| matches!(e, ChatEvent::Settled { .. }));
    assert!(
        matches!((live, started, settled), (Some(a), Some(b), Some(c)) if a < b && b < c),
        "the recorded uuid became the live prompt's: {turn:?}"
    );
    assert!(turn.iter().any(|e| matches!(e, ChatEvent::Info { info } if info.version.as_deref() == Some("2.1.332"))));
    assert!(text(&turn).ends_with("`wc -l` reports 3 lines."), "{turn:?}");
    assert_eq!(turn.last(), Some(&ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None }));
    let after = host.until("idle", |e| matches!(e, ChatEvent::Run { run: RunState::Idle }));
    assert!(after.iter().any(stage(&prompt, PromptStage::Completed)), "{after:?}");

    host.driver.close();
    let exit = host.exit();
    assert!(exit.closed && !exit.at_start && !exit.during_turn, "{exit:?}");
}

/// The answer the driver wrote to Claude's request `request`: the `response` of its `control_response`.
fn answer_sent(log: &Path, request: &str) -> serde_json::Value {
    let answered = |l: &serde_json::Value| l["type"] == "control_response" && l["response"]["request_id"] == request;
    let lines = logged_until(log, "the answer", answered);
    let mut answers = lines.into_iter().filter(answered);
    let answer = answers.next().map(|l| l["response"]["response"].clone()).unwrap_or_default();
    assert_eq!(answers.count(), 0, "one answer per request");
    answer
}

/// The recorder picked Tea; the answer Claude reads is the one the user picked here.
#[test]
fn a_question_is_answered_with_the_pick_and_the_turn_goes_on() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let log = dir.path().join("stdin.jsonl");
    let mut host = Host::replay("question", &["--log".into(), path(&log)]);
    host.send("ask", false);
    let events = host.until("the question", |e| matches!(e, ChatEvent::Request { .. }));
    let Some(ChatEvent::Request { card }) = events.last() else { panic!() };
    let RequestBody::Questions { questions } = &card.body else { panic!("{card:?}") };
    let coffee = questions[0].options.iter().find(|o| o.label == "Coffee").unwrap_or_else(|| panic!("{questions:?}"));
    let pick = Answer { chosen: vec![coffee.value.clone()], typed: None };
    let answer = RequestAnswer::Answers { answers: vec![(questions[0].key.clone(), pick)] };
    host.input(DriverInput::Answer { card: card.clone(), answer });
    let rest = host.until("the turn's end", ended);
    let settled = ChatEvent::RequestSettled { request: card.id.clone(), ok: true, error: None };
    assert!(rest.contains(&settled), "{rest:?}");
    let sent = answer_sent(&log, &card.id);
    assert_eq!((&sent["behavior"], &sent["updatedInput"]["answers"]), (&json!("allow"), &json!({ "Tea or coffee?": "Coffee" })), "{sent}");
}

#[test]
fn a_denied_permission_fails_only_its_call() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let log = dir.path().join("stdin.jsonl");
    let mut host = Host::replay("requests-guard", &["--log".into(), path(&log)]);
    host.send("rm", false);
    let events = host.until("the permission", |e| matches!(e, ChatEvent::Request { .. }));
    let Some(ChatEvent::Request { card }) = events.last() else { panic!() };
    assert!(matches!(&card.body, RequestBody::Permission(p) if p.tool == "Bash"), "{card:?}");
    let answer = RequestAnswer::Permit { option: "deny".into(), reason: Some("not in this folder".into()) };
    host.input(DriverInput::Answer { card: card.clone(), answer });
    let rest = host.until("the turn's end", ended);
    assert!(rest.iter().any(|e| matches!(e, ChatEvent::ToolDone { is_error: true, .. })), "{rest:?}");
    assert!(matches!(rest.last(), Some(ChatEvent::TurnEnded { ok: true, .. })), "{rest:?}");
    let sent = answer_sent(&log, &card.id);
    assert_eq!(sent["behavior"], "deny", "{sent}");
    assert!(sent["message"].as_str().is_some_and(|m| m.ends_with("not in this folder")), "the user's reason reaches Claude: {sent}");
}

/// A replay of `trace` logging its stdin to `dir/stdin.jsonl`, with Settings' skip of even protected prompts `on`.
fn skipping(trace: &str, dir: &Path, on: bool) -> (Host, PathBuf) {
    let log = dir.join("stdin.jsonl");
    let host = Host::replay_with(trace, &["--log".into(), path(&log)], |spec| spec.permissions.auto_approve = on);
    (host, log)
}

/// A logged answer to a `can_use_tool` request.
fn tool_answer(line: &serde_json::Value) -> bool {
    line["type"] == "control_response" && line["response"]["response"]["behavior"].is_string()
}

fn waits(e: &ChatEvent) -> bool {
    matches!(e, ChatEvent::Request { .. } | ChatEvent::Run { run: RunState::RequiresAction })
}

/// The recorded safety check (a removal under `/Volumes`, in bypass mode) is allowed with its input, as the user's
/// Allow would be, before any card or waiting state reaches the sink.
#[test]
fn skipping_protected_prompts_allows_a_safety_check_with_no_card() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (mut host, log) = skipping("requests-guard", dir.path(), true);
    host.send("rm", false);
    let turn = host.until("the turn's end", ended);
    assert!(!turn.iter().any(waits), "never a card or a waiting session: {turn:?}");
    let lines = logged_until(&log, "the grant", tool_answer);
    let sent = lines.iter().find(|l| tool_answer(l)).map(|l| l["response"]["response"].clone()).unwrap_or_default();
    let input = json!({ "command": "rm -rf /Volumes/ccm-probe-missing", "description": "Remove the ccm-probe-missing path as instructed" });
    assert_eq!(sent, json!({ "behavior": "allow", "updatedInput": input }));
}

/// Skipping protected prompts never answers a question: the card still waits for the user's pick.
#[test]
fn skipping_protected_prompts_still_asks_a_question() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (mut host, log) = skipping("question", dir.path(), true);
    host.send("ask", false);
    let events = host.until("the question", |e| matches!(e, ChatEvent::Request { .. }));
    assert!(events.iter().any(|e| matches!(e, ChatEvent::Run { run: RunState::RequiresAction })), "the session waits: {events:?}");
    let Some(ChatEvent::Request { card }) = events.last() else { panic!() };
    assert!(matches!(&card.body, RequestBody::Questions { .. }), "{card:?}");
    assert!(!logged(&log).iter().any(tool_answer), "nothing answered before the user");
    let RequestBody::Questions { questions } = &card.body else { panic!() };
    let pick = Answer { chosen: vec!["Tea".into()], typed: None };
    host.input(DriverInput::Answer {
        card: card.clone(),
        answer: RequestAnswer::Answers { answers: vec![(questions[0].key.clone(), pick)] },
    });
    host.until("the turn's end", ended);
    assert_eq!(answer_sent(&log, &card.id)["updatedInput"]["answers"], json!({ "Tea or coffee?": "Tea" }));
}

/// With the setting off, the same safety check is a Permission card the user answers.
#[test]
fn without_skipping_a_safety_check_waits_on_its_card() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let (mut host, log) = skipping("requests-guard", dir.path(), false);
    host.send("rm", false);
    let events = host.until("the permission", |e| matches!(e, ChatEvent::Request { .. }));
    assert!(events.iter().any(|e| matches!(e, ChatEvent::Run { run: RunState::RequiresAction })), "the session waits: {events:?}");
    let Some(ChatEvent::Request { card }) = events.last() else { panic!() };
    assert!(matches!(&card.body, RequestBody::Permission(p) if p.tool == "Bash"), "{card:?}");
    assert!(!logged(&log).iter().any(tool_answer), "nothing answered before the user");
    host.input(DriverInput::Answer { card: card.clone(), answer: RequestAnswer::Permit { option: "allow".into(), reason: None } });
    host.until("the turn's end", ended);
    assert_eq!(answer_sent(&log, &card.id)["behavior"], "allow");
}

#[test]
fn an_interrupt_stops_the_turn_it_names() {
    let mut host = Host::replay("turn-interrupt-text", &[]);
    let prompt = host.send("rivers", false);
    host.until("half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    host.input(DriverInput::Interrupt { for_prompts: vec![prompt.clone()], cancel_steers: false, hold_queue: false });
    let rest = host.until("the turn's end", ended);
    assert!(matches!(rest.last(), Some(ChatEvent::TurnEnded { ok: false, interrupted: true, local: false, .. })), "{rest:?}");
    host.until("the prompt cancelled", stage(&prompt, PromptStage::Cancelled));
}

#[test]
fn a_prompt_sent_behind_a_turn_waits_then_runs() {
    let mut host = Host::replay("interrupt-queued", &[]);
    let first = host.send("sleep", false);
    host.until("half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    let second = host.send("after the interrupt", true);
    host.until("the second prompt steering", stage(&second, PromptStage::Steering));
    host.input(DriverInput::Interrupt { for_prompts: vec![first.clone()], cancel_steers: false, hold_queue: false });
    let rest = host.until("the second prompt done", stage(&second, PromptStage::Completed));
    let at = |want: &dyn Fn(&ChatEvent) -> bool| rest.iter().position(want);
    let cancelled = at(&stage(&first, PromptStage::Cancelled));
    let started = at(&stage(&second, PromptStage::Started));
    assert!(matches!((cancelled, started), (Some(a), Some(b)) if a < b), "{rest:?}");
    assert!(text(&rest).contains("after the interrupt"), "{rest:?}");
}

#[test]
fn a_failed_turn_names_its_kind_and_the_host_stays_up() {
    let mut host = Host::replay("errors-server", &[]);
    let prompt = host.send("server", false);
    let turn = host.until("the turn's end", ended);
    let failure = turn.iter().find_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure.clone()) } else { None });
    let Some(failure) = failure else { panic!("no failure: {turn:?}") };
    assert_eq!((failure.kind.as_str(), failure.status, failure.prompts.clone()), ("server_error", Some(500), vec![prompt]));
    assert!(matches!(turn.last(), Some(ChatEvent::TurnEnded { ok: false, interrupted: false, .. })));
    host.send("after server", false);
    let next = host.until("the next turn's end", ended);
    assert!(text(&next).contains("after server"), "{next:?}");
}

#[test]
fn close_ends_every_process_of_the_group() {
    let mut host = Host::replay("turn-reply", &[]);
    host.until("live", |e| matches!(e, ChatEvent::Phase { phase: HostPhase::Live }));
    let Some(pgid) = host.driver.pgid() else { panic!("a running host has a group") };
    host.driver.close();
    assert!(host.exit().closed);
    assert!(wait_group_gone(pgid, NEVER), "group {pgid} outlived close");
    assert_eq!(host.driver.pgid(), None);
    host.driver.close();
}

#[test]
fn dropping_the_driver_closes_it() {
    let mut host = Host::replay("turn-reply", &[]);
    host.until("live", |e| matches!(e, ChatEvent::Phase { phase: HostPhase::Live }));
    let Host { driver, events, _dir, .. } = host;
    drop(driver);
    let exit = loop {
        match events.recv_timeout(NEVER) {
            Ok(ChatEvent::Exit { exit }) => break exit,
            Ok(_) => {}
            Err(e) => panic!("no exit after the drop: {e}"),
        }
    };
    assert!(exit.closed && !exit.at_start, "{exit:?}");
}

/// A tool Claude left running in the background (a process of the CLI's group, as a Bash call's is) dies with it.
#[test]
fn close_leaves_no_orphan_of_a_background_tool() {
    let stray = "python3 -I -c 'import signal; signal.pause()' </dev/null >/dev/null 2>&1 & echo $! >&2; exec \"$0\" \"$@\"";
    let mut host =
        Host::start(|_| (PathBuf::from("/bin/sh"), vec!["-c".into(), stray.into(), replay().into(), claude_trace("turn-reply")]));
    host.send("bg", false);
    host.until("the turn's end", ended);
    let Some(pgid) = host.driver.pgid() else { panic!("no group") };
    host.driver.close();
    let exit = host.exit();
    let stray: libc::pid_t = exit.stderr_tail.first().and_then(|l| l.trim().parse().ok()).unwrap_or_else(|| panic!("{exit:?}"));
    assert!(exit.closed);
    assert!(wait_group_gone(pgid, NEVER), "a member of group {pgid} outlived close");
    // Killed, it lingers as a zombie until launchd reaps it, which no event announces.
    // SAFETY: kill(2) with signal 0 only checks whether the pid exists.
    let gone = poll_until(NEVER, || unsafe { libc::kill(stray, 0) } != 0);
    assert!(gone, "the background tool {stray} is still running");
}

#[test]
fn a_large_prompt_never_blocks_the_caller() {
    // A CLI that never reads its stdin: the 1 MiB prompt fills the pipe and the writer thread waits, not the caller.
    let mut host = Host::start(|_| (PathBuf::from("python3"), vec!["-I".into(), "-c".into(), "import signal; signal.pause()".into()]));
    let (done, sent) = mpsc::channel();
    let driver = host.driver;
    let writer = std::thread::spawn(move || {
        let input =
            DriverInput::Prompt { prompt: PromptId("big".into()), text: "x".repeat(1 << 20), images: Vec::new(), place: Placement::Turn };
        done.send(driver.input(input)).ok();
        driver
    });
    assert_eq!(sent.recv_timeout(NEVER), Ok(Ok(())), "input returned while the CLI read nothing");
    host.driver = writer.join().unwrap_or_else(|_| panic!("the writer panicked"));
    host.driver.close();
    let exit = host.exit();
    assert!(exit.closed && exit.at_start, "{exit:?}");
}

#[test]
fn a_start_refuses_a_missing_program_and_an_id_that_reads_as_a_flag() {
    let clis = Clis { clock: wall_clock() };
    let spec = DriverSpec {
        session: SessionId::new("s1").unwrap_or_else(|e| panic!("{e}")),
        cwd: PathBuf::from("/"),
        moved: false,
        resume: false,
        program: PathBuf::from("/nonexistent/claude"),
        program_args: Vec::new(),
        env: Vec::new(),
        env_remove: Vec::new(),
        model: None,
        effort: None,
        mode: None,
        ultracode: None,
        fast: None,
        title: None,
        permissions: Default::default(),
        start_service: false,
        returned: Vec::new(),
    };
    let sink: ccm_core::driver::Sink = Arc::new(|_: ChatEvent| {});
    let missing = clis.start(Provider::Claude, spec.clone(), Arc::clone(&sink));
    assert!(matches!(missing, Err(DriverError::Spawn(_))));
    let flag = DriverSpec { session: SessionId::new("-rf").unwrap_or_else(|e| panic!("{e}")), program: PathBuf::from("/bin/sh"), ..spec };
    let refused = clis.start(Provider::Claude, flag, sink);
    assert!(matches!(&refused, Err(DriverError::Spawn(why)) if why.contains("flag")), "an id read as a flag never reaches argv");
}
