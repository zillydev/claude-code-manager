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

use crate::{NEVER, Rig};

/// Names the stand-in daemon's config (JSON) in its environment.
const STAND_IN: &str = "ORCH_STAND_IN";

/// Runs only as the stand-in daemon's process; in a normal run it passes at once.
#[test]
fn daemon() {
    let Some(config) = std::env::var_os(STAND_IN) else {
        return;
    };
    let cfg: OrchConfig = serde_json::from_str(&config.to_string_lossy()).unwrap();
    if std::env::var_os("ORCH_CHECK_ENV").is_some() {
        for key in MARKERS {
            assert!(
                std::env::var_os(key).is_none(),
                "scrub {key} before spawning the daemon"
            );
        }
        for (key, value) in CONFIG {
            assert_eq!(std::env::var(key).as_deref(), Ok(value), "preserve {key}");
        }
    }
    let clock = Arc::new(claude_code_manager_orch::clock::SystemClock::new());
    match claude_code_manager_orch::daemon::start(cfg, clock, Some(Arc::new(Shells))) {
        Ok(handle) => {
            // On a line of its own: libtest has printed the test's name without a newline.
            println!("\n{}", client::READY);
            handle.join().unwrap();
        }
        Err(why) => println!("\n{}{why}", client::FAILED),
    }
}

/// Each "CLI" is `sh` writing its environment to `<cwd>/env.txt`, saying `ready`, then reading stdin until its group ends.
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
        mut spec: DriverSpec,
        sink: Sink,
    ) -> Result<Box<dyn ChatDriver>, DriverError> {
        spec.program = "/bin/sh".into();
        let command = spec.command(&["-c", "env > env.txt; echo ready; read _"], &[]);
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
        // From a thread of its own, as a real driver's reader reports: the hosts call `start` under their lock. It reports
        // only once `env.txt` is whole; a shell that ended first says so through `Exit` alone.
        let stdout = spawned.stdout;
        std::thread::spawn(move || {
            let mut ready = String::new();
            if !matches!(std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut ready), Ok(n) if n > 0)
            {
                return;
            }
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
pub(super) struct Running(i32);

impl Running {
    fn child(cfg: &OrchConfig) -> Self {
        let pid = Journal::new(&cfg.state_dir).read_index().pid;
        assert!(
            pid > 1 && pid != std::process::id(),
            "expected a daemon child, got {pid}"
        );
        Self(i32::try_from(pid).unwrap())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // SAFETY: only signal and reap our own daemon child. A restart needs all its locks released.
        unsafe {
            libc::kill(self.0, libc::SIGKILL);
            libc::waitpid(self.0, std::ptr::null_mut(), 0);
        }
    }
}

fn command(cfg: &OrchConfig, markers: &[(&str, &str)]) -> Command {
    // Inject after the client's scrub to exercise the worker boundary independently.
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
    command
}

pub(super) fn start(cfg: &OrchConfig, markers: &[(&str, &str)]) -> Running {
    client::spawn_daemon(cfg, command(cfg, markers)).unwrap();
    Running::child(cfg)
}

pub(super) fn one(cfg: &OrchConfig, request: &Request) -> Response {
    client::request(cfg, request, None)
        .unwrap()
        .deadline(NEVER)
        .next()
        .unwrap()
        .unwrap()
}

fn spawn(cfg: &OrchConfig, work: &str) -> String {
    let request = Request::Spawn {
        automation: None,
        provider: Provider::Claude,
        cwd: work.into(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: Some("parent-x".into()),
    };
    match one(cfg, &request) {
        Response::Spawned { session, .. } => session,
        other => panic!("{other:?}"),
    }
}

const MARKERS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_ENTRYPOINT",
    "ANTIGRAVITY_CSRF_TOKEN",
    "ANTIGRAVITY_CONVERSATION_ID",
    "ANTIGRAVITY_TEST_MARKER",
    "CODEX_THREAD_ID",
    "CCM_WRITE_SNAPS",
    "CCM_SNAPS_ONLY",
    "CCM_AUTOMATION_ID",
    "CCM_AUTOMATION_RUN_ID",
    "CCM_AUTOMATION_ATTEMPT",
    "CCM_AUTOMATION_SLOT",
    "CCM_SESSION_ID",
    "CCM_PARENT_SESSION_ID",
    "CCM_BRIDGE_READY",
    "CCM_LIVE_RUN",
    "OPENCODE",
    "OPENCODE_CLIENT",
    "OPENCODE_SESSION_ID",
    "OPENCODE_TERMINAL",
];

const CONFIG: [(&str, &str); 7] = [
    ("AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "1"),
    ("AGY_CLI_AUTO_COMPACT_OVERRIDE", "100%"),
    ("CLAUDE_CONFIG_DIR", "claude"),
    ("CODEX_HOME", "codex"),
    ("CCM_AGY_HOME", "agy"),
    ("CLAUDE_CODE_OAUTH_TOKEN", "test-token"),
    ("AGY_HOME", "test-home"),
];

#[test]
fn daemon_starts_without_caller_markers_and_keeps_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = OrchConfig::in_dir(dir.path());
    let mut daemon = command(&cfg, &[]);
    daemon
        .env("ORCH_CHECK_ENV", "1")
        .envs(MARKERS.iter().map(|key| (key, "leak")))
        .envs(CONFIG);
    client::spawn_daemon(&cfg, daemon).unwrap_or_else(|err| {
        let log = std::fs::read_to_string(cfg.state_dir.join("daemon.log")).unwrap_or_default();
        panic!("{err}: {log}");
    });
    let _daemon = Running::child(&cfg);
}

#[test]
fn worker_scrubs_markers_even_when_the_daemon_inherits_them() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = OrchConfig::in_dir(dir.path());
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let markers: Vec<_> = MARKERS
        .iter()
        .map(|key| (*key, "leak"))
        .chain(CONFIG)
        .collect();
    let _daemon = start(&cfg, &markers);
    let session = spawn(&cfg, &work.display().to_string());
    let text = std::fs::read_to_string(work.join("env.txt")).unwrap();
    let env: Vec<_> = text.lines().filter_map(|l| l.split_once('=')).collect();
    for key in MARKERS {
        assert!(
            !env.contains(&(*key, "leak")),
            "scrub inherited {key} before spawning a worker"
        );
    }
    for (key, root) in [
        ("CLAUDE_CONFIG_DIR", &cfg.claude_root),
        ("CODEX_HOME", &cfg.codex_root),
        ("CCM_AGY_HOME", cfg.agy_home.as_ref().unwrap()),
    ] {
        assert!(
            env.contains(&(key, root.to_str().unwrap())),
            "preserve the resolved {key}"
        );
    }
    assert!(
        !env.iter().any(|(key, _)| key.starts_with("AGY_CLI_")),
        "Claude workers must drop the daemon's Agy settings"
    );
    assert!(env.contains(&("CLAUDE_CODE_OAUTH_TOKEN", "test-token")));
    assert!(
        env.contains(&("CCM_PARENT_SESSION_ID", "parent-x")),
        "the parent rides DriverSpec.env"
    );
    assert!(env.contains(&("CCM_SESSION_ID", &session)));
    let close = Request::Close {
        sessions: Vec::new(),
        all: true,
    };
    assert!(matches!(one(&cfg, &close), Response::Closed { .. }));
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
    assert!(matches!(one(&cfg, &Request::Ls(Default::default())), Response::Listing(_)));
}

#[test]
fn a_second_runtime_cannot_recover_a_live_daemons_journal() {
    let rig = Rig::start();
    let (id, host) = rig.spawn(Provider::Claude, None);
    let mut other = rig.cfg.clone();
    other.runtime_dir = rig.dir.path().join("run2");
    let index = other.state_dir.join("live.json");
    let journal = other.state_dir.join(format!("journal/{id}.jsonl"));
    let live = std::fs::read(&index).unwrap();
    let records = std::fs::read(&journal).unwrap();
    let result = client::request(&other, &Request::Ls(Default::default()), Some(&|| command(&other, &[])));
    if result.is_ok() {
        drop(Running::child(&other));
    }
    assert_eq!(
        std::fs::read(&index).unwrap(),
        live,
        "a second daemon overwrote live.json"
    );
    assert_eq!(
        std::fs::read(&journal).unwrap(),
        records,
        "only the owning daemon may recover a journal"
    );
    let why = result
        .err()
        .expect("a shared state directory must refuse startup");
    assert!(
        why.contains("CCM_ORCH_STATE_DIR") && why.contains(&other.state_dir.display().to_string()),
        "{why}"
    );
    assert!(!other.socket().exists());
    let Response::Listing(listing) = rig.one(Request::Ls(Default::default())) else {
        panic!("no listing")
    };
    assert_eq!(listing.sessions[0].session, id);
    assert!(listing.sessions[0].state.busy());
    assert!(!host.closed());

    other.runtime_dir.clone_from(&rig.cfg.state_dir);
    let conflict = client::request(&other, &Request::Ls(Default::default()), Some(&|| command(&other, &[])));
    assert!(
        conflict.is_err_and(|why| why.contains("CCM_ORCH_STATE_DIR")),
        "a state lock has no listening socket for a competing client"
    );
}

#[test]
fn one_directory_can_host_both_socket_and_state_even_through_a_symlink() {
    for alias in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = OrchConfig::in_dir(dir.path());
        if alias {
            cfg.prepare_runtime().unwrap();
            std::os::unix::fs::symlink(&cfg.runtime_dir, &cfg.state_dir).unwrap();
        } else {
            cfg.state_dir.clone_from(&cfg.runtime_dir);
        }
        let daemon = start(&cfg, &[]);
        client::spawn_daemon(&cfg, command(&cfg, &[])).unwrap();
        assert_eq!(
            i32::try_from(Journal::new(&cfg.state_dir).read_index().pid).unwrap(),
            daemon.0
        );
        assert!(matches!(one(&cfg, &Request::Ls(Default::default())), Response::Listing(_)));
    }
}
