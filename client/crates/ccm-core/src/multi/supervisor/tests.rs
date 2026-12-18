use super::*;
use crate::transport::LocalSocketTransport;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, PromptId};
use std::io::{self, Read};
use std::os::unix::net::{UnixListener, UnixStream};

fn accept(listener: &UnixListener, id: u64) -> io::Result<UnixStream> {
    accept_offering(listener, id, Vec::new()).map(|(s, _)| s)
}

/// A daemon's side of one handshake, its `Welcome` offering `capabilities`; the socket and the desktop's `Attach`.
fn accept_offering(listener: &UnixListener, id: u64, capabilities: Vec<String>) -> io::Result<(UnixStream, Attach)> {
    let (mut s, _) = listener.accept()?;
    s.set_read_timeout(Some(Duration::from_secs(6)))?;
    let mut prefix = [0; 8];
    s.read_exact(&mut prefix)?;
    assert_eq!(&prefix, framing::PREFACE);
    assert!(matches!(framing::read(&mut s)?, ClientFrame::Hello(_)));
    framing::write(
        &mut s,
        &ServerFrame::Welcome(Welcome {
            protocol: PROTOCOL,
            client_id: id,
            machine_id: "machine".into(),
            daemon_epoch: "same".into(),
            home: String::new(),
            os: String::new(),
            build_id: String::new(),
            server_now_ms: 0,
            capabilities,
            config_dir: String::new(),
            status_file: String::new(),
        }),
    )?;
    let ClientFrame::Attach(attach) = framing::read(&mut s)? else { panic!("no Attach after the Welcome") };
    Ok((s, attach))
}

#[test]
fn eof_replays_only_subscriptions_and_returns_an_unacknowledged_prompt() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let runtime = dir.path().join("run");
    crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
    let path = runtime.join("test.sock");
    let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
    let server = std::thread::spawn(move || -> io::Result<()> {
        let mut first = accept(&listener, 1)?;
        for _ in 0..3 {
            let _: ClientFrame = framing::read(&mut first)?;
        }
        let ClientFrame::Command { command, .. } = framing::read(&mut first)? else { panic!() };
        assert!(matches!(command.0, Command::Chat { command: ChatCommand::Send { .. }, .. }));
        drop(first);
        let mut second = accept(&listener, 2)?;
        let mut restored = Vec::new();
        loop {
            match framing::read(&mut second)? {
                ClientFrame::Command { command, .. } => {
                    assert!(!matches!(command.0, Command::Chat { command: ChatCommand::Send { .. }, .. }), "never replay ambiguous sends");
                    restored.push(command.0);
                }
                ClientFrame::Ping(nonce) => {
                    assert!(matches!(
                        restored.as_slice(),
                        [
                            Command::WindowOpened { .. },
                            Command::WindowShows { .. },
                            Command::OpenTranscript { view: 17, .. },
                            Command::Chat { command: ChatCommand::Snapshot, .. },
                            Command::Chat { command: ChatCommand::TakeReturned, .. }
                        ]
                    ));
                    framing::write(&mut second, &ServerFrame::Pong(nonce))?;
                }
                ClientFrame::Detach => return framing::write(&mut second, &ServerFrame::Detached),
                _ => panic!(),
            }
        }
    });
    let backend = DaemonBackend::connect(&LocalSocketTransport(path), "test".into(), Attach::default())?;
    let id = SessionId::new("test").map_err(|e| e.to_string())?;
    let window = "main#1".to_owned();
    backend.send(Command::WindowOpened { key: window.clone(), window_number: None });
    backend.send(Command::WindowShows { key: window.clone(), session: Some(id.clone()) });
    backend.send(Command::OpenTranscript { view: 17, session: id.clone(), branch: None });
    backend.send(Command::Chat {
        window,
        session: id,
        command: ChatCommand::Send { prompt: PromptId("one".into()), text: "once".into(), images: vec![], mode: Default::default() },
    });
    assert!(timing::poll_until(Duration::from_secs(6), || backend.welcome().client_id == 2));
    backend.ping()?;
    let events = backend.drain();
    assert!(events.iter().any(|e| matches!(e, Event::Reattached { epoch_changed: false })));
    assert!(events.iter().any(|e|matches!(e,Event::Chat(c) if matches!(&c.event,ChatEvent::Returned{returned,prompts,..} if returned[0].text=="once"&&prompts[0].0=="one"))));
    backend.detach();
    server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())
}

fn image_reply(socket: &mut UnixStream, command: Command) -> io::Result<()> {
    use ccm_domain::backend::chat::ImageAttachment;
    let image = ImageAttachment { media_type: "image/png".into(), base64: "YQ==".into() };
    let event = match command {
        Command::ReadAttachment { path } => Event::AttachmentRead { path, read: Ok(image) },
        Command::ReadImage { path } if path == "missing" => Event::ImageRead { path, read: Err("not_found".into()) },
        Command::ReadImage { path } => Event::ImageRead { path, read: Ok(image) },
        other => panic!("unexpected replay {other:?}"),
    };
    framing::write(socket, &ServerFrame::Event { operation: None, event: Box::new(WireEvent(event)) })
}

#[test]
fn unanswered_image_reads_survive_eof_and_offline_bursts_are_paced_by_results() -> Result<(), String> {
    const BURST: usize = 300;
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let runtime = dir.path().join("run");
    crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
    let path = runtime.join("test.sock");
    let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
    let (resume, paused) = mpsc::channel();
    let server = std::thread::spawn(move || -> io::Result<()> {
        let mut first = accept(&listener, 1)?;
        for _ in 0..3 {
            let ClientFrame::Command { op_id, command } = framing::read(&mut first)? else { panic!() };
            framing::write(&mut first, &ServerFrame::Ack { op_id })?;
            if matches!(&command.0,Command::ReadImage{path} if path=="missing") {
                image_reply(&mut first, command.0)?;
            }
        }
        drop(first);
        paused.recv_timeout(Duration::from_secs(5)).map_err(io::Error::other)?;
        let mut second = accept(&listener, 2)?;
        let mut held = Vec::new();
        let mut sent = 0;
        let mut ready = false;
        while sent < BURST + 3 {
            match framing::read(&mut second)? {
                ClientFrame::Ping(n) => {
                    framing::write(&mut second, &ServerFrame::Pong(n))?;
                    if n != 0 {
                        assert!((1..=3).contains(&held.len()), "limit reads until actual replies, not command acknowledgements");
                        ready = true;
                    }
                }
                ClientFrame::Command { op_id, command } => {
                    assert!(!matches!(&command.0,Command::ReadImage{path} if path=="missing"), "an answered failure is final");
                    framing::write(&mut second, &ServerFrame::Ack { op_id })?;
                    held.push(command.0);
                }
                _ => panic!(),
            }
            if ready {
                for cmd in held.drain(..) {
                    image_reply(&mut second, cmd)?;
                    sent += 1;
                }
            }
        }
        drop(second);
        let mut third = accept(&listener, 3)?;
        loop {
            match framing::read(&mut third)? {
                ClientFrame::Ping(n) => framing::write(&mut third, &ServerFrame::Pong(n))?,
                ClientFrame::Detach => return framing::write(&mut third, &ServerFrame::Detached),
                other => panic!("answered reads must not replay: {other:?}"),
            }
        }
    });
    let backend =
        DaemonBackend::connect(&LocalSocketTransport(path), "test".into(), Attach { local_preferences: true, ..Default::default() })?;
    backend.send(Command::ReadImage { path: "shared".into() });
    backend.send(Command::ReadAttachment { path: "shared".into() });
    backend.send(Command::ReadImage { path: "missing".into() });
    let connected = |id| timing::poll_until(Duration::from_secs(5), || backend.welcome().client_id == id);
    assert!(timing::poll_until(Duration::from_secs(5), || backend.generation().is_none()));
    for i in 0..BURST {
        backend.send(Command::ReadImage { path: format!("offline-{i}") });
    }
    backend.send(Command::ReadAttachment { path: "offline".into() });
    backend.send(Command::ReadImage { path: "offline-0".into() });
    let events = backend.drain();
    assert!(events.iter().any(|e| matches!(e,Event::ImageRead{path,read:Err(_)} if path=="missing")));
    assert!(
        !events.iter().any(|e| matches!(e,Event::ImageRead{path,..} if path!="missing") || matches!(e, Event::AttachmentRead { .. })),
        "offline reads must stay pending"
    );
    resume.send(()).map_err(|e| e.to_string())?;
    assert!(connected(2));
    backend.ping()?;
    assert!(connected(3));
    backend.ping()?;
    let events = backend.drain();
    let images: std::collections::BTreeSet<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::ImageRead { path, read: Ok(_) } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(images.len(), BURST + 1);
    assert!(images.contains("shared"));
    for name in ["shared", "offline"] {
        assert!(events.iter().any(|e| matches!(e,Event::AttachmentRead{path,read:Ok(_)} if path==name)));
    }
    backend.detach();
    server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())
}

/// A remote supervisor that never connects: no retry thread runs, so its state changes only by what the test calls.
fn unconnected(status: MachineStatus, retries: u32) -> Arc<DaemonBackend> {
    let snapshot = MachineSnapshot { id: Some(MachineId::Remote("m".into())), label: "box".into(), status, home: None, last_seen_ms: None };
    let mut state = State { retries, since: Some(1), ..State::default() };
    state.publish(snapshot);
    state.events.clear();
    let config = MachineConfig { id: None, label: "box".into(), ssh_target: "box".into(), ccm_path: None, enabled: true };
    let connector: Arc<dyn TransportConnector> = Arc::new(|_: &MachineConfig| Err(ConnectError::from("unreachable".to_owned())));
    let shared = Arc::new(ConnectionSupervisor {
        endpoint: Endpoint::Remote { config, connector, local: std::sync::Weak::new() },
        timing: Timing::default(),
        hello: Hello { protocol_min: PROTOCOL, protocol_max: PROTOCOL, build_id: String::new() },
        local_preferences: false,
        next: AtomicU64::new(1),
        state: Mutex::new(state),
        changed: Condvar::new(),
    });
    Arc::new(DaemonBackend { paths: DataPaths { config_dir: "/nonexistent".into(), status_file: "/nonexistent".into() }, shared })
}

#[test]
fn a_wake_restarts_a_retrying_remotes_grace_and_leaves_a_refused_one_alone() {
    let offline = unconnected(MachineStatus::Offline { last_seen_ms: None, reason: "gone".into() }, 4);
    offline.woke(50_000);
    assert_eq!(offline.snapshot().status, MachineStatus::Reconnecting { since_ms: 50_000, attempt: 4 });
    assert!(
        matches!(offline.drain().as_slice(), [Event::Machine(m)] if m.status == MachineStatus::Reconnecting { since_ms: 50_000, attempt: 4 })
    );
    let s = lock(&offline.shared.state);
    assert_eq!(s.since, Some(50_000));
    assert!(s.immediate, "the backoff wait ends at once");
    drop(s);

    let auth = unconnected(MachineStatus::Error { kind: MachineErrorKind::Auth, message: "denied".into() }, 1);
    auth.woke(60_000);
    assert_eq!(auth.snapshot().status, MachineStatus::Reconnecting { since_ms: 60_000, attempt: 1 }, "auth failures keep retrying");

    for kind in [MachineErrorKind::IdentityMismatch, MachineErrorKind::Incompatible] {
        let refused = unconnected(MachineStatus::Error { kind, message: "no".into() }, 1);
        refused.woke(70_000);
        assert!(matches!(refused.snapshot().status, MachineStatus::Error { .. }), "{kind:?} never retries");
        assert!(refused.drain().is_empty());
        assert_eq!(lock(&refused.shared.state).since, Some(1));
    }
}

#[test]
fn only_a_remote_reports_its_last_clock_offset() {
    let remote = unconnected(MachineStatus::Offline { last_seen_ms: None, reason: "gone".into() }, 0);
    assert_eq!(remote.clock_offset_ms(), 0, "never connected");
    lock(&remote.shared.state).clock_offset_ms = -1_500;
    assert_eq!(remote.clock_offset_ms(), -1_500, "kept while offline");
    let local = DaemonBackend {
        paths: remote.paths.clone(),
        shared: Arc::new(ConnectionSupervisor {
            endpoint: Endpoint::Local(Arc::new(LocalSocketTransport("/nonexistent".into()))),
            timing: Timing::default(),
            hello: remote.shared.hello.clone(),
            local_preferences: true,
            next: AtomicU64::new(1),
            state: Mutex::new(State { clock_offset_ms: 900, ..State::default() }),
            changed: Condvar::new(),
        }),
    };
    assert_eq!(local.clock_offset_ms(), 0, "this Mac's own daemon shares its clock");
}

#[test]
fn a_daemon_that_offers_no_usage_is_never_sent_a_refresh_it_cannot_decode() -> Result<(), String> {
    for offered in [Vec::new(), vec![USAGE.to_owned()]] {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let runtime = dir.path().join("run");
        crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
        let path = runtime.join("test.sock");
        let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
        let offers = offered.clone();
        let server = std::thread::spawn(move || -> io::Result<(Attach, Vec<Command>)> {
            let (mut s, attach) = accept_offering(&listener, 1, offers)?;
            let mut heard = Vec::new();
            loop {
                match framing::read(&mut s)? {
                    ClientFrame::Command { command, .. } => heard.push(command.0),
                    ClientFrame::Ping(nonce) => framing::write(&mut s, &ServerFrame::Pong(nonce))?,
                    ClientFrame::Detach => {
                        framing::write(&mut s, &ServerFrame::Detached)?;
                        return Ok((attach, heard));
                    }
                    _ => {}
                }
            }
        });
        let backend = DaemonBackend::connect(&LocalSocketTransport(path), "test".into(), Attach::default())?;
        backend.send(Command::RefreshUsage { provider: None });
        backend.send(Command::LoadSettings);
        backend.ping()?;
        backend.detach();
        let (attach, heard) = server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())?;
        assert_eq!(attach.capabilities, desktop_capabilities(), "this desktop declares its wire capabilities");
        let refreshes = heard.iter().filter(|c| matches!(c, Command::RefreshUsage { .. })).count();
        assert_eq!(refreshes, usize::from(!offered.is_empty()), "offered {offered:?}: heard {heard:?}");
        assert!(heard.iter().any(|c| matches!(c, Command::LoadSettings)), "the rest still goes: {heard:?}");
    }
    Ok(())
}

#[test]
fn a_daemon_without_media_snapshots_gets_downgraded_read_image() -> Result<(), String> {
    let key = ccm_domain::backend::TurnImageKey {
        session: SessionId::new("s1").map_err(|e| e.to_string())?,
        turn: "a1".into(),
        block: 0,
        path: "/tmp/shot.png".into(),
    };
    for offered in [Vec::<String>::new(), vec![MEDIA_SNAPSHOTS.into()]] {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let runtime = dir.path().join("run");
        crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
        let path = runtime.join("test.sock");
        let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
        let offers = offered.clone();
        let server = std::thread::spawn(move || -> io::Result<Vec<Command>> {
            let (mut s, _) = accept_offering(&listener, 1, offers)?;
            let mut heard = Vec::new();
            loop {
                match framing::read(&mut s)? {
                    ClientFrame::Command { command, .. } => heard.push(command.0),
                    ClientFrame::Ping(nonce) => framing::write(&mut s, &ServerFrame::Pong(nonce))?,
                    ClientFrame::Detach => {
                        framing::write(&mut s, &ServerFrame::Detached)?;
                        return Ok(heard);
                    }
                    _ => {}
                }
            }
        });
        let backend = DaemonBackend::connect(&LocalSocketTransport(path), "test".into(), Attach::default())?;
        backend.send(Command::ReadTurnImage { key: key.clone() });
        backend.ping()?;
        backend.detach();
        let heard = server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())?;
        if offered.is_empty() {
            assert!(
                heard.iter().any(|c| matches!(c, Command::ReadImage { path } if path == "/tmp/shot.png")),
                "older daemon gets ReadImage: {heard:?}"
            );
            assert!(!heard.iter().any(|c| matches!(c, Command::ReadTurnImage { .. })), "never ReadTurnImage: {heard:?}");
        } else {
            assert!(
                heard.iter().any(|c| matches!(c, Command::ReadTurnImage { key: got } if got == &key)),
                "capable daemon gets ReadTurnImage: {heard:?}"
            );
        }
    }
    Ok(())
}
