//! The daemon as a separate process, started as `ccm` starts one (`client::spawn_daemon`): this test binary runs itself
//! as the daemon (`daemon` below, with `ORCH_STAND_IN` naming its config), hosting each session's "CLI" as a real `sh`
//! in a `ChildGroup`. So the environment a worker gets and what a SIGKILLed daemon leaves behind are the real ones.

use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ccm_core::driver::{ChatDriver, DriverError, DriverFactory, DriverInput, DriverSpec, Sink};
use ccm_core::process::{ChildGroup, wait_group_gone};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatEvent, ChatInfo, HostExit, RunState};
use claude_code_manager_orch::client;
use claude_code_manager_orch::config::OrchConfig;
use claude_code_manager_orch::journal::Journal;
use claude_code_manager_orch::protocol::{Request, Response};

use crate::NEVER;

/// Names the stand-in daemon's config (JSON) in its environment.
const STAND_IN: &str = "ORCH_STAND_IN";

/// Runs only as the stand-in daemon's process; in a normal run it passes at once.
#[test]
fn daemon() {
    let Some(config) = std::env::var_os(STAND_IN) else {
        return;
    };
    let cfg: OrchConfig = serde_json::from_str(&config.to_string_lossy()).unwrap();
    let clock = Arc::new(claude_code_manager_orch::clock::SystemClock::new());
    match claude_code_manager_orch::daemon::start(cfg, clock, Some(Arc::new(Shells))) {
        Ok(handle) => {
            // On a line of its own: libtest has printed the test's name without a newline.
            println!("\n{}", client::READY);
            handle.join();
        }
        Err(why) => println!("\n{}{why}", client::FAILED),
    }
}

/// Each "CLI" is `sh` writing its environment to `<cwd>/env.txt`, then reading stdin until its group ends.
struct Shells;

struct Shell {
    group: ChildGroup,
    _stdin: std::process::ChildStdin,
    closed: Arc<AtomicBool>,
}

impl DriverFactory for Shells {
    fn start(
        &self,
        provider: Provider,
        spec: DriverSpec,
        sink: Sink,
    ) -> Result<Box<dyn ChatDriver>, DriverError> {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "env > env.txt; read _"])
            .current_dir(&spec.cwd)
            .envs(spec.env.iter().map(|(k, v)| (k, v)));
        for key in &spec.env_remove {
            command.env_remove(key);
        }
        let closed = Arc::new(AtomicBool::new(false));
        let (on_exit, said) = (Arc::clone(&closed), Arc::clone(&sink));
        let spawned = ChildGroup::spawn(command, move |status| {
            let closed = on_exit.load(Ordering::SeqCst);
            let exit = HostExit {
                code: status.code(),
                stderr_tail: Vec::new(),
                closed,
                at_start: false,
                during_turn: false,
                spawn_failed: false,
            };
            said(ChatEvent::Exit { exit });
        })
        .map_err(|e| DriverError::Spawn(e.to_string()))?;
        // From a thread of its own, as a real driver's reader reports: the hosts call `start` under their lock.
        std::thread::spawn(move || {
            sink(ChatEvent::Info {
                info: ChatInfo {
                    provider,
                    ..ChatInfo::default()
                },
            });
            sink(ChatEvent::Run {
                run: RunState::Running,
            });
        });
        Ok(Box::new(Shell {
            group: spawned.group,
            _stdin: spawned.stdin,
            closed,
        }))
    }
}

impl ChatDriver for Shell {
    fn provider(&self) -> Provider {
        Provider::Claude
    }

    fn input(&self, _: DriverInput) -> Result<(), DriverError> {
        Ok(())
    }

    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.group.terminate();
    }

    fn pgid(&self) -> Option<i32> {
        Some(self.group.pgid())
    }
}

/// A stand-in daemon's process, killed when the test ends (its workers' groups go with it).
struct Running(i32);

impl Drop for Running {
    fn drop(&mut self) {
        // SAFETY: kill(2) on the stand-in daemon this test started; it reads no memory of ours.
        unsafe { libc::kill(self.0, libc::SIGKILL) };
    }
}

/// A stand-in daemon process on `cfg`, started as a client starts one; `markers` reach its environment past the
/// client's own scrub (as a daemon started from inside a Claude Code session might have them).
fn start(cfg: &OrchConfig, markers: &[(&str, &str)]) -> Running {
    let mut command = Command::new("/usr/bin/env");
    command.args(markers.iter().map(|(k, v)| format!("{k}={v}")));
    command.arg(std::env::current_exe().unwrap()).args([
        "--exact",
        "stand_in::daemon",
        "--nocapture",
        "--test-threads=1",
    ]);
    command
        .env(STAND_IN, serde_json::to_string(cfg).unwrap())
        .env("CLAUDECODE", "1");
    client::spawn_daemon(cfg, command).unwrap();
    Running(i32::try_from(Journal::new(&cfg.state_dir).read_index().pid).unwrap())
}

fn spawn(cfg: &OrchConfig, work: &str) -> String {
    let request = Request::Spawn {
        provider: Provider::Claude,
        cwd: work.into(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: Some("parent-x".into()),
    };
    match client::request(cfg, &request, None)
        .unwrap()
        .deadline(NEVER)
        .next()
        .unwrap()
        .unwrap()
    {
        Response::Spawned { session, .. } => session,
        other => panic!("{other:?}"),
    }
}

/// The worker's environment, as it wrote it.
fn worker_env(work: &std::path::Path) -> Vec<(String, String)> {
    let text = std::fs::read_to_string(work.join("env.txt")).unwrap();
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

#[test]
fn a_worker_never_sees_its_callers_claude_code_markers_and_learns_its_parent() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = OrchConfig::in_dir(dir.path());
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let _daemon = start(
        &cfg,
        &[
            ("CLAUDE_CODE_SESSION_ID", "leak"),
            ("CLAUDE_CODE_ENTRYPOINT", "cli"),
        ],
    );
    let session = spawn(&cfg, &work.display().to_string());
    let env = worker_env(&work);
    let names: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
    for marker in [
        "CLAUDECODE",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_CODE_ENTRYPOINT",
    ] {
        assert!(
            !names.contains(&marker),
            "{marker} reached the worker: {names:?}"
        );
    }
    assert!(
        env.contains(&("CCM_PARENT_SESSION_ID".into(), "parent-x".into())),
        "the parent rides DriverSpec.env"
    );
    assert!(env.contains(&("CCM_SESSION_ID".into(), session.clone())));
    let close = Request::Close {
        sessions: Vec::new(),
        all: true,
    };
    assert!(matches!(
        client::request(&cfg, &close, None)
            .unwrap()
            .deadline(NEVER)
            .next(),
        Some(Ok(Response::Closed { .. }))
    ));
}

#[test]
fn a_sigkilled_daemon_takes_every_worker_process_group_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = OrchConfig::in_dir(dir.path());
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let killed = start(&cfg, &[]);
    let session = spawn(&cfg, &work.display().to_string());
    let index = Journal::new(&cfg.state_dir).read_index();
    let pgid = index
        .sessions
        .iter()
        .find(|l| l.session == session)
        .and_then(|l| l.pgid)
        .unwrap();
    assert!(ccm_core::process::group_alive(pgid));
    drop(killed);
    assert!(
        wait_group_gone(pgid, NEVER),
        "the worker's group outlived its SIGKILLed daemon"
    );
    // Its locks died with it: a new daemon takes the runtime dir where the killed one ran.
    let _fresh = start(&cfg, &[]);
    assert!(matches!(
        client::request(&cfg, &Request::Ls, None)
            .unwrap()
            .deadline(NEVER)
            .next(),
        Some(Ok(Response::Listing(_)))
    ));
}
