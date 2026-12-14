use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};

use claude_code_manager_orch::client;
use claude_code_manager_orch::protocol::{Request, Response};

use crate::{NEVER, OrchConfig, Rig};

#[test]
fn different_roots_refuse_hello_before_a_different_build_can_retire_the_daemon() {
    let rig = Rig::start();
    let mut other = rig.cfg.clone();
    other.build_id = "newer".into();
    other.agy_home = Ok(rig.dir.path().join("other"));
    let result = client::request(
        &other,
        &Request::Ls,
        Some(&|| panic!("must not start a daemon")),
    );
    assert!(result.is_err_and(|why| why.contains("CCM_ORCH_RUNTIME_DIR")));
    rig.sync();
}

#[test]
fn a_legacy_client_cannot_use_a_store_without_naming_its_roots() {
    let rig = Rig::start();
    let mut stream = UnixStream::connect(rig.socket()).unwrap();
    stream.set_read_timeout(Some(NEVER)).unwrap();
    let request = r#"{"build":"older","request":{"op":"ls"}}"#;
    writeln!(stream, "{request}").unwrap();
    let reply: Response = serde_json::from_reader(stream).unwrap();
    assert!(
        matches!(reply, Response::Error { message, .. } if message.contains("CCM_ORCH_RUNTIME_DIR"))
    );
}

#[test]
fn a_busy_legacy_daemon_cannot_verify_roots() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = OrchConfig::in_dir(dir.path());
    std::fs::create_dir(&cfg.runtime_dir).unwrap();
    let listener = UnixListener::bind(cfg.socket()).unwrap();
    let daemon = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        drop(listener);
        BufReader::new(&stream)
            .read_line(&mut String::new())
            .unwrap();
        let hello = r#"{"type":"hello","build":"older","retiring":true,"busy":true}"#;
        writeln!(stream, "{hello}").unwrap();
    });
    let result = client::request(
        &cfg,
        &Request::Ls,
        Some(&|| panic!("must not replace a busy daemon")),
    );
    daemon.join().unwrap();
    assert!(result.is_err_and(|why| why.contains("CCM_ORCH_RUNTIME_DIR")));
}

#[test]
fn a_client_of_another_build_replaces_an_idle_daemon() {
    let mut rig = Rig::start();
    let mut other = rig.cfg.clone();
    other.build_id = "newer".into();
    let hello = client::request(&other, &Request::Hello, None)
        .unwrap()
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(
        hello,
        Response::Hello {
            checks_roots: true,
            build: "test".into(),
            retiring: true,
            busy: false
        }
    );
    rig.exited();
}
