//! L4 (`make test-live`): the daemon on the installed `claude`, `agy`, `codex` and `opencode`, each test in its own signed-in
//! sandbox (ccm-core's `live_sandbox`, which `scripts/orch-live.sh` hands the sign-ins to): spawn, wait, a follow-up
//! send, a background command's wake, stop, the app's lock refused while the daemon hosts the session, and close; and a fork that goes on (`fork`).
//! Real model turns on each CLI's cheapest settings, OpenCode's on a scripted model, so only `--ignored` runs them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

// The client's file, formatted by the client's rustfmt.toml: the root workspace's `cargo fmt` must not reflow it.
#[rustfmt::skip]
#[path = "../../../../client/crates/ccm-core/tests/shared/live_sandbox.rs"]
mod live_sandbox;
mod automation;
mod fork;
mod guidance;

use std::sync::{Arc, mpsc};
use std::time::Duration;

use ccm_core::hosts::{HostStores, Hosts};
use ccm_core::persist::{ConfigDir, ReturnedStore};
use ccm_core::real::{APP_OWNER, EnvRoots, LoginEnv, RealConfig, host_kit, wall_clock};
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, PromptId, SendMode};
use ccm_domain::session::{Provider, SessionId};
use ccm_domain::{Command, Event};
use claude_code_manager_core::session::reader::{Kind, address};
use claude_code_manager_core::store::opencode::testkit as opencode_kit;
use claude_code_manager_orch::clock::SystemClock;
use claude_code_manager_orch::config::OrchConfig;
use claude_code_manager_orch::journal::Journal;
use claude_code_manager_orch::protocol::{
    Request, Response, SendAction, State, WaitReport, WaitSpec, code,
};
use claude_code_manager_orch::{client, daemon};

use live_sandbox::{OpenCode, Sandbox, record, tally};
use opencode_kit::model::{Say, script};
use serde_json::json;

/// Bounds one real turn; a passing one takes seconds.
const TURN: Duration = Duration::from_secs(150);

struct Live {
    /// The installed OpenCode, in its test, whose service ends with it.
    _opencode: Option<OpenCode>,
    sandbox: Sandbox,
    /// The socket's folder: short, as a socket's path must be, and the test's own.
    _run: tempfile::TempDir,
    cfg: OrchConfig,
    provider: Provider,
}

impl Live {
    fn start(provider: Provider) -> Live {
        let sandbox = Sandbox::new();
        let opencode = (provider == Provider::OpenCode).then(|| sandbox.opencode(Some(&json!({}))));
        let run = tempfile::tempdir().unwrap();
        let mut cfg = OrchConfig::in_dir(&sandbox.root.join("orch"));
        cfg.shim_exe = Some(
            std::env::var_os("CCM_SHIM_TEST_EXE")
                .expect("run through scripts/orch-live.sh")
                .into(),
        );
        cfg.runtime_dir = run.path().join("run");
        cfg.claude_root.clone_from(&sandbox.claude);
        cfg.claude_config_dir = Some(sandbox.claude.clone());
        cfg.agy_home = Ok(sandbox.agy_home.clone());
        cfg.agy_root = sandbox.agy_store();
        cfg.codex_root = sandbox.codex_root();
        cfg.opencode = Some(opencode_kit::home(&sandbox.opencode_home()));
        cfg.home = (provider == Provider::OpenCode).then(|| sandbox.home());
        cfg.path = Some(sandbox.path());
        daemon::start(cfg.clone(), Arc::new(SystemClock::new()), None).unwrap();
        Live {
            _opencode: opencode,
            sandbox,
            _run: run,
            cfg,
            provider,
        }
    }

    fn call(&self, request: Request) -> Response {
        let mut responses = client::request(&self.cfg, &request, None)
            .unwrap()
            .deadline(TURN);
        responses
            .next()
            .unwrap_or_else(|| panic!("no answer to {request:?}"))
            .unwrap()
    }

    fn wait(&self, session: &str, idle: bool) -> WaitReport {
        let spec = WaitSpec {
            sessions: vec![session.into()],
            idle,
            timeout_ms: Some(120_000),
            ..WaitSpec::default()
        };
        match self.call(Request::Wait(spec)) {
            Response::Waited(report) => report,
            other => panic!("{other:?}"),
        }
    }

    fn wait_for_reply(&self, session: &str, word: &str) {
        let report = self.wait(session, false);
        assert_eq!(report.code, code::DONE, "{report:?}");
        let doc = address::open(&daemon::disk::roots(&self.cfg), session)
            .unwrap()
            .doc;
        let prompt = doc
            .turns
            .iter()
            .rposition(|t| t.kind == Kind::User)
            .unwrap();
        assert_eq!(
            report.sessions[0].read,
            format!("ccm session read {session} --from {}", doc.turns[prompt].n)
        );
        let replies = &doc.turns[prompt + 1..];
        assert!(
            replies
                .iter()
                .any(|t| t.kind == Kind::Assistant && t.prose().to_lowercase().contains(word)),
            "expected {word} in the on-disk reply after the last prompt: {replies:?}"
        );
    }

    fn send(&self, session: &str, prompt: &str, answers: &[&[Say]]) -> SendAction {
        match self.call(Request::Send {
            session: session.into(),
            prompt: asking(self.provider, prompt, answers),
            now: false,
            model: None,
            effort: None,
        }) {
            Response::Sent { action, .. } => action,
            other => panic!("{other:?}"),
        }
    }

    fn pgid(&self, session: &str) -> Option<i32> {
        Journal::new(&self.cfg.state_dir)
            .read_index()
            .sessions
            .into_iter()
            .find(|l| l.session == session)
            .and_then(|l| l.pgid)
    }

    /// The app's own `Hosts` over this sandbox, as `Claude Code Manager` takes locks: its `Send` to a session the daemon
    /// hosts must fail to start, naming the daemon, and start no CLI.
    fn app_is_refused(&self, session: &str, cwd: &str) {
        let roots = EnvRoots {
            claude_root: self.cfg.claude_root.clone(),
            claude_config_dir: self.cfg.claude_config_dir.clone(),
            agy_root: self.cfg.agy_root.clone(),
            agy_home: self.cfg.agy_home.clone(),
            codex_root: self.cfg.codex_root.clone(),
            opencode: self.cfg.opencode.clone(),
        };
        let real = RealConfig::headless(
            roots,
            ConfigDir::new(&self.cfg.config_dir),
            None,
            Arc::new(LoginEnv::with_path(self.cfg.path.clone())),
            wall_clock(),
        );
        let kit = host_kit(&real, &Default::default(), APP_OWNER);
        let (tx, rx) = mpsc::channel();
        let stores = HostStores::returning(Arc::new(ReturnedStore::new(
            self.sandbox.root.join("app-returned.json"),
        )));
        let hosts = Hosts::new(
            kit.factory,
            kit.launch,
            Arc::new(move |batch: Vec<Event>| drop(tx.send(batch))),
            stores,
        );
        hosts.handle(Command::WindowOpened {
            key: "main#1".into(),
            window_number: None,
        });
        let id = SessionId::new(session).unwrap();
        hosts.know(id.clone(), self.provider, cwd.into());
        let send = ChatCommand::Send {
            prompt: PromptId("app".into()),
            text: "from the app".into(),
            images: Vec::new(),
            mode: SendMode::Queue,
        };
        hosts.handle(Command::Chat {
            session: id,
            window: "main#1".into(),
            command: send,
        });
        // Bounded: a start the lock let through would answer no Exit, and the test fails rather than hangs.
        let exit = std::iter::from_fn(|| rx.recv_timeout(TURN).ok())
            .flatten()
            .find_map(|e| match e {
                Event::Chat(env) => match env.event {
                    ChatEvent::Exit { exit } => Some(exit),
                    _ => None,
                },
                _ => None,
            });
        let exit = exit.unwrap_or_else(|| panic!("the app's start was neither refused nor ended"));
        assert!(
            exit.spawn_failed
                && exit
                    .stderr_tail
                    .iter()
                    .any(|l| l.contains("the ccm session daemon")),
            "{exit:?}"
        );
    }
}

/// `prompt` for `provider`'s model. To OpenCode's, which is scripted, it says what to answer, request by request.
fn asking(provider: Provider, prompt: &str, answers: &[&[Say]]) -> String {
    match provider {
        Provider::OpenCode => format!("{prompt}{}", script(answers)),
        Provider::Claude | Provider::Agy | Provider::Codex => prompt.to_owned(),
    }
}

/// What a background command asks each CLI for; the turn should end while it runs.
fn background_prompt(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => {
            "Use the Bash tool with run_in_background set to true to run `sleep 6`, then reply with only the word started. Do not wait for it."
        }
        Provider::Agy | Provider::Codex | Provider::OpenCode => {
            "Start the shell command `sleep 6` in the background (do not wait for it to finish), then reply with only the word started."
        }
    }
}

fn lifecycle(provider: Provider) {
    let live = Live::start(provider);
    let cwd = live.sandbox.workdir(provider, "orch").display().to_string();
    let spawned = live.call(Request::Spawn {
        automation: None,
        provider,
        cwd: cwd.clone(),
        prompt: asking(
            provider,
            "Reply with only the word ready.",
            &[&[Say::text("ready")]],
        ),
        model: (provider == Provider::Agy).then(|| "gemini-4-carbon-low".into()),
        effort: None,
        parent: Some("test-owner".into()),
    });
    let Response::Spawned { session, .. } = spawned else {
        panic!("{spawned:?}")
    };
    record("sessions", std::slice::from_ref(&session));
    if let Some(pgid) = live.pgid(&session) {
        record("groups", &[pgid.to_string()]);
    }
    live.wait_for_reply(&session, "ready");
    let parents = ccm_core::persist::ParentsStore::new(
        ConfigDir::new(&live.cfg.config_dir).spawn_parents_json(),
    );
    assert_eq!(parents.load().unwrap()[&session], "test-owner");

    live.app_is_refused(&session, &cwd);

    assert_eq!(
        live.send(
            &session,
            "Reply with only the word again.",
            &[&[Say::text("again")]]
        ),
        SendAction::Started
    );
    live.wait_for_reply(&session, "again");

    let sleep = json!({ "command": "sleep 6", "description": "Sleep", "background": true });
    live.send(
        &session,
        background_prompt(provider),
        &[&[Say::call("shell", sleep)], &[Say::text("started")]],
    );
    let turn = live.wait(&session, false);
    assert_eq!(
        turn.code,
        code::DONE,
        "the turn's end wakes the wait: {turn:?}"
    );
    let background = turn.sessions[0].state == State::BackgroundWork;
    eprintln!(
        "orch-live: {} background work after the turn: {background} ({} commands)",
        provider.as_str(),
        turn.sessions[0].background
    );
    // Claude and OpenCode report their background tasks; agy's and Codex's reporting is not pinned here, so theirs stays
    // logged only.
    assert!(
        matches!(provider, Provider::Agy | Provider::Codex) || background,
        "the turn ended with its background command running, so the session must be in BackgroundWork: {turn:?}"
    );
    let idle = live.wait(&session, true);
    assert_eq!(
        (idle.code, idle.sessions[0].state),
        (code::DONE, State::Idle),
        "--idle waits the background work out: {idle:?}"
    );

    live.send(
        &session,
        "Count from 1 to 400, one number per line, with no other text.",
        &[&[Say::Slow {
            parts: 400,
            gap_ms: 50,
        }]],
    );
    assert!(matches!(
        live.call(Request::Stop {
            session: session.clone()
        }),
        Response::Stopped { .. }
    ));
    let stopped = live.wait(&session, false);
    assert_eq!(
        stopped.code,
        code::DONE,
        "a stop is never a failure: {stopped:?}"
    );

    let pgid = live.pgid(&session);
    assert!(matches!(
        live.call(Request::Close {
            sessions: vec![session.clone()],
            all: false
        }),
        Response::Closed { .. }
    ));
    let locks = claude_code_manager_orch::lock::sessions(&live.cfg);
    assert_eq!(
        locks.holder(&session),
        None,
        "close lets go of the session's lock"
    );
    if let Some(pgid) = pgid {
        assert!(
            ccm_core::process::wait_group_gone(pgid, Duration::from_secs(10)),
            "the CLI's group outlived close"
        );
    }
}

#[test]
#[ignore = "real model turns: make test-live"]
fn claude_session_lifecycle() {
    tally(Provider::Claude, "orch_claude_session_lifecycle", || {
        lifecycle(Provider::Claude)
    });
}

#[test]
#[ignore = "real model turns: make test-live"]
fn agy_session_lifecycle() {
    tally(Provider::Agy, "orch_agy_session_lifecycle", || {
        lifecycle(Provider::Agy)
    });
}

#[test]
#[ignore = "real model turns: make test-live"]
fn codex_session_lifecycle() {
    tally(Provider::Codex, "orch_codex_session_lifecycle", || {
        lifecycle(Provider::Codex)
    });
}

#[test]
#[ignore = "the installed opencode: make test-live"]
fn opencode_session_lifecycle() {
    tally(
        Provider::OpenCode,
        "orch_opencode_session_lifecycle",
        || lifecycle(Provider::OpenCode),
    );
}

#[test]
#[ignore = "real CLI turns through scripts/orch-live.sh"]
fn claude_workspace_guidance() {
    tally(Provider::Claude, "claude_workspace_guidance", || {
        guidance::verify(Provider::Claude)
    });
}
#[test]
#[ignore = "real CLI turns through scripts/orch-live.sh"]
fn codex_workspace_guidance() {
    tally(Provider::Codex, "codex_workspace_guidance", || {
        guidance::verify(Provider::Codex)
    });
}
#[test]
#[ignore = "real CLI turns through scripts/orch-live.sh"]
fn agy_workspace_guidance() {
    tally(Provider::Agy, "agy_workspace_guidance", || {
        guidance::verify(Provider::Agy)
    });
}
#[test]
#[ignore = "the installed opencode through scripts/orch-live.sh"]
fn opencode_workspace_guidance() {
    tally(Provider::OpenCode, "opencode_workspace_guidance", || {
        guidance::verify(Provider::OpenCode)
    });
}

#[test]
#[ignore = "real automation turns through scripts/orch-live.sh"]
fn claude_automation_reload() {
    tally(Provider::Claude, "claude_automation_reload", || {
        automation::verify(Provider::Claude)
    });
}

#[test]
#[ignore = "real automation turns through scripts/orch-live.sh"]
fn agy_automation_reload() {
    tally(Provider::Agy, "agy_automation_reload", || {
        automation::verify(Provider::Agy)
    });
}

#[test]
#[ignore = "real automation turns through scripts/orch-live.sh"]
fn codex_automation_reload() {
    tally(Provider::Codex, "codex_automation_reload", || {
        automation::verify(Provider::Codex)
    });
}

#[test]
#[ignore = "the installed opencode through scripts/orch-live.sh"]
fn opencode_automation_reload() {
    tally(Provider::OpenCode, "opencode_automation_reload", || {
        automation::verify(Provider::OpenCode)
    });
}

#[test]
#[ignore = "real CLI turns through scripts/orch-live.sh"]
fn claude_session_fork() {
    tally(Provider::Claude, "orch_claude_session_fork", || {
        fork::verify(Provider::Claude)
    });
}

#[test]
#[ignore = "real CLI turns through scripts/orch-live.sh"]
fn agy_session_fork() {
    tally(Provider::Agy, "orch_agy_session_fork", || {
        fork::verify(Provider::Agy)
    });
}

#[test]
#[ignore = "real CLI turns through scripts/orch-live.sh"]
fn codex_session_fork() {
    tally(Provider::Codex, "orch_codex_session_fork", || {
        fork::verify(Provider::Codex)
    });
}

#[test]
#[ignore = "the installed opencode through scripts/orch-live.sh"]
fn opencode_session_fork() {
    tally(Provider::OpenCode, "orch_opencode_session_fork", || {
        fork::verify(Provider::OpenCode)
    });
}
