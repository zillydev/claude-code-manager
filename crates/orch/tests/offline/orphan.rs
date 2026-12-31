//! A daemon whose files are deleted under it: no client can reach it again, so it must end instead of running for good.

use std::fs;
use std::os::unix::net::UnixListener;
use std::sync::Arc;

use ccm_domain::Provider;
use claude_code_manager_orch::clock::VirtualClock;
use claude_code_manager_orch::config::OrchConfig;
use claude_code_manager_orch::daemon::{self, Handle};
use claude_code_manager_orch::journal::Journal;
use claude_code_manager_orch::protocol::{Request, Response, WatchKind};

use crate::script::Factory;
use crate::{LOOK, NEVER, Rig};

/// How the daemon ended. One still running is leaked, since joining it would hang the test instead of failing it.
fn ended(daemon: Handle) -> Result<(), String> {
    if ccm_core::timing::poll_until(NEVER, || daemon.finished()) {
        return daemon.join();
    }
    std::mem::forget(daemon);
    panic!("the daemon outlived its files");
}

#[test]
fn an_idle_daemon_exits_after_its_folders_are_deleted() {
    let mut rig = Rig::start();
    let daemon = rig.daemon.take().unwrap();
    rig.sync();
    fs::remove_dir_all(&rig.cfg.runtime_dir).unwrap();
    fs::remove_dir_all(&rig.cfg.state_dir).unwrap();
    rig.clock.advance(rig.cfg.timers.daemon_idle_ms);
    assert_eq!(ended(daemon), Ok(()));
    assert!(
        !rig.cfg.runtime_dir.exists() && !rig.cfg.state_dir.exists(),
        "an exit must not bring back folders the user deleted"
    );
}

#[test]
fn a_daemon_ends_its_sessions_and_exits_once_its_runtime_dir_is_gone() {
    let mut rig = Rig::start();
    let (_, host) = rig.spawn(Provider::Claude, None);
    let daemon = rig.daemon.take().unwrap();
    fs::remove_dir_all(&rig.cfg.runtime_dir).unwrap();
    rig.clock.advance(LOOK);
    assert_eq!(ended(daemon), Ok(()));
    assert!(host.closed(), "nothing could reach the session again");
}

/// What its sessions say reaches the journal at once, before the daemon next looks at its socket.
#[test]
fn a_session_that_speaks_after_the_folders_are_deleted_does_not_bring_them_back() {
    let mut rig = Rig::start();
    let (session, host) = rig.spawn(Provider::Claude, None);
    let mut heard = rig.open(Request::Watch {
        sessions: vec![session],
        tools_only: false,
    });
    rig.sync();
    let daemon = rig.daemon.take().unwrap();
    fs::remove_dir_all(&rig.cfg.runtime_dir).unwrap();
    fs::remove_dir_all(&rig.cfg.state_dir).unwrap();
    host.turn_ended("done");
    let said = heard.find(|line| {
        matches!(line, Ok(Response::Watch(line)) if line.kind == WatchKind::Reply && line.text == "done")
    });
    assert!(said.is_some());
    rig.clock.advance(LOOK);
    assert_eq!(ended(daemon), Ok(()));
    assert!(!rig.cfg.runtime_dir.exists() && !rig.cfg.state_dir.exists());
}

/// A service manager restarts only a daemon that failed.
#[test]
fn a_persistent_daemon_that_lost_its_socket_fails_so_its_service_restarts_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = OrchConfig::in_dir(dir.path());
    cfg.timers.persist = true;
    let clock = VirtualClock::new();
    let start = || {
        let (factory, _) = Factory::new();
        daemon::start(cfg.clone(), Arc::new(clock.clone()), Some(factory)).unwrap()
    };
    let first = start();
    clock.advance(LOOK);
    fs::remove_file(cfg.socket()).unwrap();
    clock.advance(LOOK);
    let why = ended(first).unwrap_err();
    assert!(why.contains(&cfg.socket().display().to_string()), "{why}");
    let second = start();
    assert!(cfg.socket().exists());
    second.shutdown().unwrap();
}

#[test]
fn a_daemon_leaves_the_socket_that_replaced_its_own_alone() {
    let mut rig = Rig::start();
    let daemon = rig.daemon.take().unwrap();
    rig.sync();
    fs::remove_dir_all(&rig.cfg.runtime_dir).unwrap();
    rig.cfg.prepare_runtime().unwrap();
    let _successor = UnixListener::bind(rig.socket()).unwrap();
    rig.clock.advance(LOOK);
    assert_eq!(ended(daemon), Ok(()));
    assert!(rig.socket().exists(), "the successor's socket was removed");
}

/// Its folders deleted and made again for the next daemon, whose locks and index stand at the paths it knows.
#[test]
fn a_daemon_leaves_its_successors_locks_and_index_alone() {
    let mut rig = Rig::start();
    let first = rig.daemon.take().unwrap();
    // Its sessions change after the successor wrote its index, and end as it exits.
    let (old, host) = rig.spawn(Provider::Claude, None);
    fs::remove_dir_all(&rig.cfg.runtime_dir).unwrap();
    fs::remove_dir_all(&rig.cfg.state_dir).unwrap();

    let start = |rig: &Rig| {
        let (factory, started) = Factory::new();
        let daemon = daemon::start(rig.cfg.clone(), Arc::new(rig.clock.clone()), Some(factory))?;
        Ok::<_, String>((daemon, started))
    };
    let (second, started) = start(&rig).unwrap();
    (rig.daemon, rig.started) = (Some(second), started);
    let (session, _live) = rig.spawn(Provider::Claude, None);
    let hosted = || -> Vec<String> {
        let index = Journal::new(&rig.cfg.state_dir).read_index();
        index.sessions.into_iter().map(|s| s.session).collect()
    };
    assert_eq!(hosted(), std::slice::from_ref(&session));
    host.turn_ended("done");
    rig.clock.advance(LOOK);
    assert_eq!(ended(first), Ok(()));
    assert_eq!(hosted(), [session], "the successor's index was overwritten");
    let journaled = Journal::new(&rig.cfg.state_dir).records(&old);
    assert_eq!(journaled, [], "the successor's journal was written to");

    let refused = start(&rig)
        .map(|(third, _)| drop(third.shutdown()))
        .unwrap_err();
    assert!(
        refused.contains("another daemon already serves"),
        "{refused}"
    );
}

#[test]
fn a_daemon_that_still_has_its_socket_stays_up() {
    let rig = Rig::start();
    let (_, host) = rig.spawn(Provider::Claude, None);
    for _ in 0..3 {
        rig.advance(LOOK);
    }
    assert!(matches!(rig.one(Request::Hello), Response::Hello { .. }));
    assert!(!host.closed());
}
