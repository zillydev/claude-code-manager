use crate::{LOOK, NEVER};
use ccm_core::{
    Backend,
    timing::poll_until,
    transport::{DaemonBackend, LocalSocketTransport},
};
use ccm_domain::{Command as Ask, Event, Provider, SessionId, SessionState, backend::wire::Attach};
use claude_code_manager_orch::{
    OrchConfig, client,
    clock::VirtualClock,
    daemon, lock,
    protocol::{Envelope, Request, Response, State},
};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::{fs::PermissionsExt, net::UnixListener};
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::Duration;

#[test]
fn shim_process() {
    if std::env::var_os("CCM_SHIM_HARNESS").is_some() {
        println!();
        ccm_core::shim::serve(std::io::stdin().lock()).unwrap();
    }
}

/// A daemon's config in `root` whose Claude is the scripted stand-in, run in a real shim.
fn shimmed(root: &std::path::Path) -> OrchConfig {
    let mut cfg = OrchConfig::in_dir(root);
    for sub in ["home", "claude", "bin", "work"] {
        fs::create_dir(root.join(sub)).unwrap();
    }
    fs::create_dir_all(&cfg.config_dir).unwrap();
    fs::write(
        cfg.config_dir.join("config.json"),
        r#"{"integrations":{"publishStatus":true}}"#,
    )
    .unwrap();
    let shim = root.join("bin/ccm");
    let claude = root.join("bin/claude");
    fs::write(&shim,format!("#!/bin/sh\ntest \"$1\" = _shim || exit 1\nexec /usr/bin/env -i HOME='{}' CCM_SHIM_HARNESS=1 '{}' --exact reload::shim_process --nocapture\n",root.join("home").display(),std::env::current_exe().unwrap().display())).unwrap();
    fs::write(
        &claude,
        format!(
            "#!/usr/bin/python3 -I\n{}",
            include_str!("../../../cli/tests/live/stand_in_claude.py")
        ),
    )
    .unwrap();
    for exe in [&shim, &claude] {
        fs::set_permissions(exe, fs::Permissions::from_mode(0o700)).unwrap();
    }
    cfg.shim_exe = Some(shim);
    cfg.path = Some(root.join("bin").display().to_string());
    cfg
}

fn call(cfg: &OrchConfig, request: Request) -> Response {
    client::request(cfg, &request, None)
        .unwrap()
        .deadline(NEVER)
        .next()
        .unwrap()
        .unwrap()
}

fn spawn(cfg: &OrchConfig, root: &std::path::Path) -> String {
    let request = Request::Spawn {
        automation: None,
        provider: Provider::Claude,
        cwd: root.join("work").display().to_string(),
        prompt: "hang".into(),
        parent: None,
        model: None,
        effort: None,
    };
    match call(cfg, request) {
        Response::Spawned { session, .. } => session,
        other => panic!("{other:?}"),
    }
}

/// Only the socket file went (a cleaner of old temp files), so what runs is still there for the next daemon.
#[test]
fn a_daemon_whose_socket_is_deleted_leaves_its_live_session_to_the_next_one() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = shimmed(dir.path());
    let clock = VirtualClock::new();
    let start = || daemon::start(cfg.clone(), Arc::new(clock.clone()), None).unwrap();
    let live = |cfg| match call(cfg, Request::Ls(Default::default())) {
        Response::Listing(list) => list
            .sessions
            .into_iter()
            .map(|s| (s.session, s.state))
            .collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    let first = start();
    let session = spawn(&cfg, dir.path());
    assert_eq!(live(&cfg), [(session.clone(), State::Running)]);
    fs::remove_file(cfg.socket()).unwrap();
    assert!(poll_until(NEVER, || {
        clock.advance(LOOK);
        first.finished()
    }));
    first.join().unwrap();
    let second = start();
    assert_eq!(live(&cfg), [(session, State::Running)]);
    assert!(matches!(
        call(
            &cfg,
            Request::Close {
                sessions: vec![],
                all: true
            }
        ),
        Response::Closed { .. }
    ));
    second.shutdown().unwrap();
}

/// Its shim, ended with the test whatever became of the daemon.
struct Shim(ccm_core::run::Identity);

impl Shim {
    fn of(cfg: &OrchConfig, session: &str) -> Shim {
        let holder = lock::sessions(cfg).holder(session).unwrap();
        Shim(ccm_core::run::Identity::capture(holder.pid).unwrap())
    }
}

impl Drop for Shim {
    fn drop(&mut self) {
        self.0.kill();
    }
}

/// A folder is deleted file by file, so a look can find its socket gone and the rest still there.
#[test]
fn a_session_ends_when_its_folder_is_deleted_right_after_the_socket() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = shimmed(dir.path());
    let clock = VirtualClock::new();
    let daemon = daemon::start(cfg.clone(), Arc::new(clock.clone()), None).unwrap();
    let session = spawn(&cfg, dir.path());
    let shim = Shim::of(&cfg, &session);
    fs::remove_file(cfg.socket()).unwrap();
    clock.advance(LOOK);
    // Long enough for that look; one that comes later finds both gone, which must end the session too.
    poll_until(Duration::from_millis(300), || daemon.finished());
    fs::remove_dir_all(&cfg.runtime_dir).unwrap();
    fs::remove_dir_all(&cfg.state_dir).unwrap();
    assert!(poll_until(NEVER, || {
        clock.advance(LOOK);
        daemon.finished()
    }));
    daemon.join().unwrap();
    // The shim says its session ended before its own process exits.
    assert!(
        poll_until(NEVER, || !shim.0.alive()),
        "no daemon can find the session again"
    );
    assert!(!cfg.runtime_dir.exists() && !cfg.state_dir.exists());
}

/// A daemon in a process of its own, whose time moves on by a look with each line it reads.
#[test]
fn daemon_process() {
    let Ok(cfg) = std::env::var("CCM_TEST_DAEMON") else {
        return;
    };
    let clock = VirtualClock::new();
    let cfg = serde_json::from_str(&cfg).unwrap();
    let daemon = daemon::start(cfg, Arc::new(clock.clone()), None).unwrap();
    std::thread::spawn(move || {
        for _ in std::io::stdin().lines() {
            clock.advance(LOOK);
        }
    });
    daemon.join().ok();
}

/// A stop of such a service kills every process under it, so a session left behind would be cut off mid-write.
#[test]
fn a_lost_socket_leaves_sessions_only_under_a_service_that_spares_them() {
    for spares in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut cfg = shimmed(root);
        cfg.timers.persist = true;
        let manager = root.join("manager");
        fs::create_dir(&manager).unwrap();
        let plist = manager.join("service.plist");
        let abandon = format!("<key>AbandonProcessGroup</key><{spares}/>");
        fs::write(&plist, format!("<plist><dict>{abandon}</dict></plist>")).unwrap();
        let mode = if spares { "process" } else { "control-group" };
        let script = format!(
            "#!/bin/sh\ncase \"$*\" in\n*MainPID*) echo $PPID ;;\n*KillMode*) echo {mode} ;;\n*) printf 'pid = %s\\npath = %s\\n' $PPID '{}' ;;\nesac\n",
            plist.display()
        );
        for tool in ["launchctl", "systemctl"] {
            let tool = manager.join(tool);
            fs::write(&tool, &script).unwrap();
            fs::set_permissions(tool, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "reload::daemon_process", "--nocapture"])
            .env_clear()
            .env("HOME", root.join("home"))
            .env("PATH", format!("{}:/usr/bin:/bin", manager.display()))
            .env("CCM_TEST_DAEMON", serde_json::to_string(&cfg).unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        assert!(poll_until(NEVER, || client::running(&cfg).unwrap()));
        let shim = Shim::of(&cfg, &spawn(&cfg, root));
        fs::remove_file(cfg.socket()).unwrap();
        let mut time = child.stdin.take().unwrap();
        let exited = poll_until(NEVER, || {
            writeln!(time).ok();
            child.try_wait().unwrap().is_some()
        });
        if !exited {
            child.kill().unwrap();
        }
        assert!(exited, "the daemon outlived its socket");
        if spares {
            assert!(
                shim.0.alive(),
                "the next daemon has no session to take over"
            );
        } else {
            assert!(
                poll_until(NEVER, || !shim.0.alive()),
                "the service would cut the session off"
            );
        }
        assert_eq!(cfg.runtime_dir.join("handoff.json").exists(), spares);
    }
}

/// A state dir that is no longer its own can be the next daemon's, so nothing is handed over through it.
#[test]
fn a_daemon_whose_state_dir_went_with_its_socket_hands_nothing_over() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = shimmed(dir.path());
    let clock = VirtualClock::new();
    let daemon = daemon::start(cfg.clone(), Arc::new(clock.clone()), None).unwrap();
    spawn(&cfg, dir.path());
    fs::remove_file(cfg.socket()).unwrap();
    fs::remove_dir_all(&cfg.state_dir).unwrap();
    assert!(poll_until(NEVER, || {
        clock.advance(LOOK);
        daemon.finished()
    }));
    daemon.join().unwrap();
    assert!(
        !cfg.runtime_dir.join("handoff.json").exists() && !cfg.state_dir.join("live.json").exists()
    );
}

#[test]
fn desktop_reconnects_to_the_same_host_in_a_new_epoch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cfg = shimmed(root);
    let clock = VirtualClock::new();
    let start = || daemon::start(cfg.clone(), Arc::new(clock.clone()), None).unwrap();
    let call = |request| call(&cfg, request);
    let first = start();
    let session = spawn(&cfg, root);
    let ui = DaemonBackend::connect(
        &LocalSocketTransport(cfg.socket()),
        "desktop".into(),
        Attach::default(),
    )
    .unwrap();
    let (tx, rx) = mpsc::channel();
    ui.add_waker(Arc::new(move || {
        tx.send(()).ok();
    }));
    let epoch = ui.welcome().daemon_epoch;
    let key = "main#9";
    ui.send(Ask::WindowOpened {
        key: key.into(),
        window_number: Some(73),
    });
    ui.send(Ask::ClaimHosts {
        key: key.into(),
        sessions: vec![SessionId::new(session.clone()).unwrap()],
    });
    let status_window = || {
        let bytes = fs::read(cfg.config_dir.join("session-status.json")).ok()?;
        let doc: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        doc["sessions"][&session]["window"].as_i64()
    };
    let wait = |reconnected: bool| {
        let mut attached = !reconnected;
        let mut running = false;
        while !attached || !running {
            for event in ui.drain() {
                match event {
                    Event::Reattached { epoch_changed } => {
                        assert!(epoch_changed);
                        attached = true;
                    }
                    Event::Activity(rows) => {
                        running |= rows.iter().any(|row| {
                            row.session.as_str() == session
                                && row.state == SessionState::Running
                                && row.window.as_deref() == Some(key)
                        })
                    }
                    _ => {}
                }
            }
            if !attached || !running {
                rx.recv_timeout(NEVER).unwrap();
            }
        }
        ui.ping().unwrap();
    };
    wait(false);
    assert!(poll_until(NEVER, || status_window() == Some(73)));
    assert_eq!(call(Request::Reload), Response::Reloading);
    first.join().unwrap();
    let second = start();
    wait(true);
    assert!(
        poll_until(NEVER, || status_window() == Some(73)),
        "replaying a window must restore its hosted sessions in the status file"
    );
    assert_ne!(ui.welcome().daemon_epoch, epoch);
    assert!(matches!(
        call(Request::Close {
            sessions: vec![],
            all: true
        }),
        Response::Closed { .. }
    ));
    ui.detach();
    assert!(matches!(call(Request::Hello), Response::Hello { .. }));
    clock.advance(60_000);
    assert!(poll_until(NEVER, || second.finished()));
    second.join().unwrap();
}

#[test]
fn rejecting_or_ignoring_reload_keeps_the_original_verb_on_the_compatible_daemon() {
    for reject in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = OrchConfig::in_dir(dir.path());
        cfg.build_id = "1.0-1-42".into();
        cfg.prepare_runtime().unwrap();
        let listener = UnixListener::bind(cfg.socket()).unwrap();
        let _daemon = ccm_core::session_lock::LockDir {
            dir: cfg.runtime_dir.clone(),
            owner: "test".into(),
        }
        .acquire("daemon")
        .unwrap();
        let server = std::thread::spawn(move || {
            for expected in [
                Request::Hello,
                Request::Reload,
                Request::Stop {
                    session: "a".into(),
                },
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                let request = serde_json::from_str::<Envelope>(&line).unwrap().request;
                assert_eq!(request, expected);
                let reply = match request {
                    Request::Hello => {
                        r#"{"type":"hello","build":"1.0-1-41","protocol":2,"retiring":false,"checks_roots":true,"duplex":true}"#
                    }
                    Request::Reload if reject => {
                        r#"{"type":"error","message":"unknown verb","code":1}"#
                    }
                    Request::Reload => continue,
                    _ => r#"{"type":"stopped","session":"a","escalate_after_ms":1}"#,
                };
                writeln!(stream, "{reply}").unwrap();
            }
        });
        let stop = Request::Stop {
            session: "a".into(),
        };
        let mut replies =
            client::request(&cfg, &stop, Some(&|| panic!("cannot replace this daemon")))
                .unwrap()
                .deadline(NEVER);
        assert!(matches!(replies.next(), Some(Ok(Response::Stopped { .. }))));
        server.join().unwrap();
    }
}
