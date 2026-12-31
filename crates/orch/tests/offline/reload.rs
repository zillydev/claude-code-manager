use crate::NEVER;
use ccm_core::{
    Backend,
    transport::{DaemonBackend, LocalSocketTransport},
};
use ccm_domain::{Command, Event, Provider, SessionId, SessionState, backend::wire::Attach};
use claude_code_manager_orch::{
    OrchConfig, client,
    clock::VirtualClock,
    daemon,
    protocol::{Envelope, Request, Response, State},
};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::{fs::PermissionsExt, net::UnixListener};
use std::sync::{Arc, mpsc};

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
    clock.advance(10_000);
    assert!(ccm_core::timing::poll_until(NEVER, || first.finished()));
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
    clock.advance(10_000);
    assert!(ccm_core::timing::poll_until(NEVER, || daemon.finished()));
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
    ui.send(Command::WindowOpened {
        key: key.into(),
        window_number: Some(73),
    });
    ui.send(Command::ClaimHosts {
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
    assert!(ccm_core::timing::poll_until(NEVER, || status_window() == Some(73)));
    assert_eq!(call(Request::Reload), Response::Reloading);
    first.join().unwrap();
    let second = start();
    wait(true);
    assert!(
        ccm_core::timing::poll_until(NEVER, || status_window() == Some(73)),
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
    assert!(ccm_core::timing::poll_until(NEVER, || second.finished()));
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
