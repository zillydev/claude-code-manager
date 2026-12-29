use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};

use claude_code_manager_orch::client;
use claude_code_manager_orch::protocol::{LINE_MAX, Request, Response};

use crate::{NEVER, OrchConfig, Rig};

#[test]
fn different_roots_refuse_hello_even_when_the_build_differs() {
    let rig = Rig::start();
    let mut other = rig.cfg.clone();
    other.build_id = "newer".into();
    other.agy_home = Ok(rig.dir.path().join("other"));
    let result = client::request(
        &other,
        &Request::Ls(Default::default()),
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
    cfg.prepare_runtime().unwrap();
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
        &Request::Ls(Default::default()),
        Some(&|| panic!("must not replace a busy daemon")),
    );
    daemon.join().unwrap();
    assert!(result.is_err_and(|why| why.contains("CCM_ORCH_RUNTIME_DIR")));
}

#[test]
fn compatible_builds_share_an_idle_daemon() {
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
            retiring: false,
            duplex: true,
            protocol: 2,
            line: LINE_MAX,
            busy: false
        }
    );
    rig.advance(60_000);
    rig.exited();
}

#[test]
fn incompatible_protocol_ranges_refuse_both_transports_without_retiring_the_daemon() {
    use ccm_core::transport::framing;
    use ccm_domain::backend::wire::{ClientFrame, Hello, PROTOCOL, ServerFrame};
    let mut rig = Rig::start();
    let mut socket = UnixStream::connect(rig.socket()).unwrap();
    socket.set_read_timeout(Some(NEVER)).unwrap();
    socket.write_all(framing::PREFACE).unwrap();
    let hello = Hello {
        protocol_min: PROTOCOL + 1,
        protocol_max: PROTOCOL + 2,
        build_id: rig.cfg.build_id.clone(),
    };
    framing::write(&mut socket, &ClientFrame::Hello(hello)).unwrap();
    assert!(
        matches!(framing::read(&mut socket).unwrap(),ServerFrame::Error{message,..} if message.contains("protocol"))
    );
    let mut socket = UnixStream::connect(rig.socket()).unwrap();
    socket.set_read_timeout(Some(NEVER)).unwrap();
    let envelope = serde_json::json!({"build":rig.cfg.build_id,"protocol_min":claude_code_manager_orch::protocol::LINE_MAX+1,"protocol_max":claude_code_manager_orch::protocol::LINE_MAX+2,"request":{"op":"hello"}});
    writeln!(socket, "{envelope}").unwrap();
    assert!(
        matches!(serde_json::from_reader(socket).unwrap(),Response::Error{message,..} if message.contains("protocol"))
    );
    rig.advance(60_000);
    rig.exited();
}

#[test]
fn v1_is_supported_only_on_the_line_transport() {
    use ccm_core::transport::framing;
    use ccm_domain::backend::wire::{ClientFrame, Hello, ServerFrame};
    let rig = Rig::start();
    let mut stream = UnixStream::connect(rig.socket()).unwrap();
    stream.set_read_timeout(Some(NEVER)).unwrap();
    stream.write_all(framing::PREFACE).unwrap();
    framing::write(
        &mut stream,
        &ClientFrame::Hello(Hello {
            protocol_min: 1,
            protocol_max: 1,
            build_id: "old".into(),
        }),
    )
    .unwrap();
    assert!(
        matches!(framing::read(&mut stream).unwrap(),ServerFrame::Error{message,..} if message.contains("incompatible"))
    );
    let mut stream = UnixStream::connect(rig.socket()).unwrap();
    stream.set_read_timeout(Some(NEVER)).unwrap();
    writeln!(stream,"{}",serde_json::json!({"build":"old","protocol_min":1,"protocol_max":1,"request":{"op":"hello"}})).unwrap();
    assert!(matches!(
        serde_json::from_reader(stream).unwrap(),
        Response::Hello { protocol: 2, .. }
    ));
}
