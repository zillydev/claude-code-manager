//! `ClaudeDriver` over `scripts/fake-claude` (Claude Code 2.1.332's stand-in, run with `python3 -I` on a temp
//! `CLAUDE_CONFIG_DIR` sandbox). Every step waits on the event that says it happened, never on a clock: the `hold`
//! scenario parks a turn mid-reply until an interrupt reaches it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};

use ccm_core::claude::{ClaudeDriver, ClaudeDriverFactory};
use ccm_core::driver::{ChatDriver, DriverError, DriverFactory, DriverInput, DriverSpec, TitleHint};
use ccm_core::process::wait_group_gone;
use ccm_core::timing::poll_until;
use ccm_domain::backend::chat::{Applied, BlockKind, ChatEvent, HostExit, HostPhase, PromptId, PromptStage, RunState};
use ccm_domain::backend::request::{Answer, RequestAnswer, RequestBody};
use ccm_domain::{Provider, SessionId};

use crate::{NEVER, ended};

fn fake_claude() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scripts/fake-claude")
}

/// A fresh session's spec for the stand-in in `dir`: `config/` its `CLAUDE_CONFIG_DIR`, `work/` its folder.
pub(super) fn sandbox_spec(dir: &Path) -> DriverSpec {
    let (config, work) = (dir.join("config"), dir.join("work"));
    for d in [&config, &work] {
        std::fs::create_dir_all(d).unwrap_or_else(|e| panic!("{}: {e}", d.display()));
    }
    DriverSpec {
        session: SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap_or_else(|e| panic!("{e}")),
        cwd: work,
        resume: false,
        program: PathBuf::from("python3"),
        program_args: vec!["-I".into(), path(&fake_claude())],
        env: vec![("CLAUDE_CONFIG_DIR".into(), path(&config))],
        env_remove: vec!["CLAUDE_CODE_ENTRYPOINT".into()],
        model: None,
        effort: None,
        mode: None,
        ultracode: false,
        title: Some(TitleHint::default()),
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
    /// The stand-in, started fresh on a new session in a sandbox of its own.
    pub(super) fn fake() -> Host {
        Host::fake_with(|_| {})
    }

    /// The stand-in, with `edit` changing the spec last.
    pub(super) fn fake_with(edit: impl FnOnce(&mut DriverSpec)) -> Host {
        Host::start_with(|dir| (PathBuf::from("python3"), vec!["-I".into(), path(&fake_claude())], dir), edit)
    }

    /// `command` gets the temp dir and gives the program and the args before the driver's own.
    pub(super) fn start(command: impl FnOnce(&Path) -> (PathBuf, Vec<String>, &Path)) -> Host {
        Host::start_with(command, |_| {})
    }

    /// As `start`, with `edit` changing the spec last.
    pub(super) fn start_with(command: impl FnOnce(&Path) -> (PathBuf, Vec<String>, &Path), edit: impl FnOnce(&mut DriverSpec)) -> Host {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
        let config = dir.path().join("config");
        let (program, program_args, _) = command(dir.path());
        let mut spec = DriverSpec { program, program_args, ..sandbox_spec(dir.path()) };
        edit(&mut spec);
        let session = spec.session.clone();
        let (tx, events) = mpsc::channel();
        let driver = ClaudeDriver::start(spec, Arc::new(move |e: ChatEvent| drop(tx.send(e)))).unwrap_or_else(|e| panic!("start: {e}"));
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
        let input = DriverInput::Prompt { prompt: prompt.clone(), text: text.into(), images: Vec::new(), behind };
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

pub(super) fn path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn stage(prompt: &PromptId, stage: PromptStage) -> impl Fn(&ChatEvent) -> bool {
    move |e| matches!(e, ChatEvent::Prompt { prompt: p, stage: s } if p == prompt && *s == stage)
}

fn text(events: &[ChatEvent]) -> String {
    events.iter().filter_map(|e| if let ChatEvent::Delta { text, .. } = e { Some(text.as_str()) } else { None }).collect()
}

#[test]
fn a_full_turn_streams_settles_and_ends() {
    let mut host = Host::fake();
    let prompt = host.send("hello there", false);
    let turn = host.until("the turn's end", ended);
    let at = |want: &dyn Fn(&ChatEvent) -> bool| turn.iter().position(want);
    let live = at(&|e| matches!(e, ChatEvent::Phase { phase: HostPhase::Live }));
    let started = at(&stage(&prompt, PromptStage::Started));
    let settled = at(&|e| matches!(e, ChatEvent::Settled { .. }));
    assert!(matches!((live, started, settled), (Some(a), Some(b), Some(c)) if a < b && b < c), "{turn:?}");
    assert!(turn.iter().any(|e| matches!(e, ChatEvent::Info { info } if info.version.as_deref() == Some("2.1.332"))));
    assert!(turn.iter().any(|e| matches!(e, ChatEvent::Settings(Applied { model: Some(_), .. }))), "get_settings was answered");
    assert!(text(&turn).contains("Echo: hello there"), "{turn:?}");
    assert_eq!(turn.last(), Some(&ChatEvent::TurnEnded { ok: true, interrupted: false, local: false, text: None }));
    let after = host.until("idle", |e| matches!(e, ChatEvent::Run { run: RunState::Idle }));
    assert!(after.iter().any(stage(&prompt, PromptStage::Completed)), "{after:?}");

    host.driver.close();
    let exit = host.exit();
    assert!(exit.closed && !exit.at_start && !exit.during_turn, "{exit:?}");
}

#[test]
fn a_question_is_answered_and_the_turn_goes_on() {
    let mut host = Host::fake();
    host.send("ask", false);
    let events = host.until("the question", |e| matches!(e, ChatEvent::Request { .. }));
    let Some(ChatEvent::Request { card }) = events.last() else { panic!() };
    let RequestBody::Questions { questions } = &card.body else { panic!("{card:?}") };
    let pick = Answer { chosen: vec![questions[0].options[0].value.clone()], typed: None };
    let answer = RequestAnswer::Answers { answers: vec![(questions[0].key.clone(), pick)] };
    host.input(DriverInput::Answer { card: card.clone(), answer });
    let rest = host.until("the turn's end", ended);
    let settled = ChatEvent::RequestSettled { request: card.id.clone(), ok: true, error: None };
    assert!(rest.contains(&settled), "{rest:?}");
    assert!(text(&rest).contains("You picked First option"), "{rest:?}");
}

#[test]
fn a_denied_permission_fails_only_its_call() {
    let mut host = Host::fake();
    host.send("perm bash", false);
    let events = host.until("the permission", |e| matches!(e, ChatEvent::Request { .. }));
    let Some(ChatEvent::Request { card }) = events.last() else { panic!() };
    assert!(matches!(&card.body, RequestBody::Permission(p) if p.tool == "Bash"), "{card:?}");
    let answer = RequestAnswer::Permit { option: "deny".into(), reason: Some("not in this folder".into()) };
    host.input(DriverInput::Answer { card: card.clone(), answer });
    let rest = host.until("the turn's end", ended);
    assert!(rest.iter().any(|e| matches!(e, ChatEvent::ToolDone { is_error: true, .. })), "{rest:?}");
    assert!(matches!(rest.last(), Some(ChatEvent::TurnEnded { ok: true, .. })), "{rest:?}");
}

#[test]
fn an_interrupt_stops_the_turn_it_names() {
    let mut host = Host::fake();
    let prompt = host.send("hold", false);
    host.until("half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    host.input(DriverInput::Interrupt { for_prompts: vec![prompt.clone()] });
    let rest = host.until("the turn's end", ended);
    assert_eq!(rest.last(), Some(&ChatEvent::TurnEnded { ok: false, interrupted: true, local: false, text: None }));
    host.until("the prompt cancelled", stage(&prompt, PromptStage::Cancelled));
}

#[test]
fn a_prompt_sent_behind_a_turn_waits_then_runs() {
    let mut host = Host::fake();
    let first = host.send("hold", false);
    host.until("half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    let second = host.send("after the stop", true);
    host.until("the second prompt queued", stage(&second, PromptStage::Queued));
    host.input(DriverInput::Interrupt { for_prompts: vec![first.clone()] });
    let rest = host.until("the second prompt done", stage(&second, PromptStage::Completed));
    let at = |want: &dyn Fn(&ChatEvent) -> bool| rest.iter().position(want);
    let cancelled = at(&stage(&first, PromptStage::Cancelled));
    let started = at(&stage(&second, PromptStage::Started));
    assert!(matches!((cancelled, started), (Some(a), Some(b)) if a < b), "{rest:?}");
    assert!(text(&rest).contains("Echo: after the stop"), "{rest:?}");
}

#[test]
fn a_failed_turn_names_its_kind_and_the_host_stays_up() {
    let mut host = Host::fake();
    let prompt = host.send("error server", false);
    let turn = host.until("the turn's end", ended);
    let failure = turn.iter().find_map(|e| if let ChatEvent::Failure { failure } = e { Some(failure.clone()) } else { None });
    let Some(failure) = failure else { panic!("no failure: {turn:?}") };
    assert_eq!((failure.kind.as_str(), failure.status, failure.prompts.clone()), ("server_error", Some(500), vec![prompt]));
    assert!(matches!(turn.last(), Some(ChatEvent::TurnEnded { ok: false, interrupted: false, .. })));
    host.send("still here", false);
    let next = host.until("the next turn's end", ended);
    assert!(text(&next).contains("Echo: still here"));
}

#[test]
fn a_crash_mid_turn_is_an_exit_during_the_turn() {
    let mut host = Host::fake();
    host.send("crash", false);
    let exit = host.exit();
    assert!(!exit.closed && !exit.at_start && exit.during_turn, "{exit:?}");
    assert_eq!(exit.code, Some(1));
    assert_eq!(exit.stderr_tail, ["fake-claude: crashed mid-turn on purpose"]);
    assert_eq!(host.driver.input(DriverInput::SendNow), Err(DriverError::Gone));
}

#[test]
fn a_cli_that_dies_before_initialize_exits_at_start() {
    let mut host = Host::start(|dir| {
        let holds = dir.join("config/fake-claude");
        std::fs::create_dir_all(&holds).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(holds.join("holds"), "fail-start\n").unwrap_or_else(|e| panic!("{e}"));
        (PathBuf::from("python3"), vec!["-I".into(), path(&fake_claude())], dir)
    });
    let exit = host.exit();
    assert!(exit.at_start && !exit.closed && !exit.during_turn, "{exit:?}");
    assert_eq!(exit.code, Some(1));
    assert!(exit.stderr_tail.iter().any(|l| l.contains("failed to start on purpose")), "{exit:?}");
}

#[test]
fn close_ends_every_process_of_the_group() {
    let mut host = Host::fake();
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
    let mut host = Host::fake();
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
    let stray = "python3 -I -c 'import signal; signal.pause()' </dev/null >/dev/null 2>&1 & echo $! >&2; exec python3 -I \"$0\" \"$@\"";
    let mut host = Host::start(|dir| (PathBuf::from("/bin/sh"), vec!["-c".into(), stray.into(), path(&fake_claude())], dir));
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
    let mut host =
        Host::start(|dir| (PathBuf::from("python3"), vec!["-I".into(), "-c".into(), "import signal; signal.pause()".into()], dir));
    let (done, sent) = mpsc::channel();
    let mut driver = host.driver;
    let writer = std::thread::spawn(move || {
        let input = DriverInput::Prompt { prompt: PromptId("big".into()), text: "x".repeat(1 << 20), images: Vec::new(), behind: false };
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
fn the_factory_starts_claude_only() {
    let factory = ClaudeDriverFactory;
    let spec = DriverSpec {
        session: SessionId::new("s1").unwrap_or_else(|e| panic!("{e}")),
        cwd: PathBuf::from("/"),
        resume: false,
        program: PathBuf::from("/nonexistent/claude"),
        program_args: Vec::new(),
        env: Vec::new(),
        env_remove: Vec::new(),
        model: None,
        effort: None,
        mode: None,
        ultracode: false,
        title: None,
    };
    let sink: ccm_core::driver::Sink = Arc::new(|_: ChatEvent| {});
    let agy = factory.start(Provider::Agy, spec.clone(), Arc::clone(&sink));
    assert!(matches!(agy, Err(DriverError::Unsupported(_))));
    let missing = factory.start(Provider::Claude, spec.clone(), Arc::clone(&sink));
    assert!(matches!(missing, Err(DriverError::Spawn(_))));
    let flag = DriverSpec { session: SessionId::new("-rf").unwrap_or_else(|e| panic!("{e}")), program: PathBuf::from("/bin/sh"), ..spec };
    let refused = factory.start(Provider::Claude, flag, sink);
    assert!(matches!(&refused, Err(DriverError::Spawn(why)) if why.contains("flag")), "an id read as a flag never reaches argv");
}

/// Runs `scripts/hold VERB start` on the stand-in in `config`, which must succeed.
fn hold_start(config: &Path, verb: &str) {
    let hold = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scripts/hold");
    let status = std::process::Command::new("python3")
        .args(["-I", &path(&hold), verb, "start", "--sandbox", &path(config)])
        .status()
        .unwrap_or_else(|e| panic!("scripts/hold: {e}"));
    assert!(status.success(), "hold {verb} start: {status}");
}

#[test]
fn a_stop_before_claude_answers_initialize_cancels_the_prompt_it_never_read() {
    let mut config = PathBuf::new();
    let mut host = Host::start(|dir| {
        config = dir.join("config");
        std::fs::create_dir_all(config.join("fake-claude")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(config.join("fake-claude/holds"), "start\n").unwrap_or_else(|e| panic!("{e}"));
        (PathBuf::from("python3"), vec!["-I".into(), path(&fake_claude())], dir)
    });
    let prompt = host.send("never read", false);
    hold_start(&config, "wait");
    host.input(DriverInput::Interrupt { for_prompts: Vec::new() });
    hold_start(&config, "release");
    let events = host.until("the cancel", stage(&prompt, PromptStage::Cancelled));
    assert!(events.contains(&ChatEvent::Phase { phase: HostPhase::Live }), "{events:?}");
    assert!(!events.iter().any(stage(&prompt, PromptStage::Started)), "Claude never got it: {events:?}");
    host.send("next one", false);
    let turn = host.until("the next turn", ended);
    assert!(text(&turn).contains("Echo: next one") && !text(&turn).contains("never read"), "the host stays: {turn:?}");
}

/// The stand-in streams `reply`'s thinking as its summary only once ccm set the display, which ccm does ahead of the
/// prompt when the user's settings ask for summaries; otherwise thinking arrives empty, as on the wire.
#[test]
fn thinking_arrives_summarized_when_the_users_settings_ask_for_it() {
    let thinking_text = |summaries: bool| {
        let mut host = Host::fake_with(|spec| spec.env.extend(summaries.then(|| ("FAKE_CLAUDE_SUMMARIES".into(), "1".into()))));
        host.send("reply", false);
        let turn = host.until("the turn's end", ended);
        let thinking = turn.iter().find_map(|e| match e {
            ChatEvent::BlockStart { message_id, index, block: BlockKind::Thinking, .. } => Some((message_id.clone(), *index)),
            _ => None,
        });
        let Some((message, at)) = thinking else { panic!("no thinking: {turn:?}") };
        let deltas = turn.iter().filter_map(|e| match e {
            ChatEvent::Delta { message_id, index, text } if *message_id == message && *index == at => Some(text.as_str()),
            _ => None,
        });
        deltas.collect::<String>()
    };
    let summary = thinking_text(true);
    assert!(summary.starts_with("I'll read notes.txt first"), "summarized: {summary:?}");
    assert_eq!(thinking_text(false), "", "the user's settings ask for none");
}
