use super::*;
use crate::transport::LocalSocketTransport;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, PromptId};
use std::io::{self, Read};
use std::os::unix::net::{UnixListener, UnixStream};

/// Bounds every wait for the other side: only a stuck one reaches it, however busy the machine.
const NEVER: Duration = Duration::from_secs(30);

fn accept(listener: &UnixListener, id: u64) -> io::Result<UnixStream> {
    accept_offering(listener, id, Vec::new()).map(|(s, _)| s)
}

/// A daemon's side of one handshake, its `Welcome` offering `capabilities`; the socket and the desktop's `Attach`.
fn accept_offering(listener: &UnixListener, id: u64, capabilities: Vec<String>) -> io::Result<(UnixStream, Attach)> {
    let mut capabilities = capabilities;
    for cap in [PROJECTS, TODOS] {
        if !capabilities.iter().any(|c| c == cap) {
            capabilities.push(cap.into());
        }
    }
    let mut s = offer(listener, id, capabilities)?;
    let ClientFrame::Attach(attach) = framing::read(&mut s)? else { panic!("no Attach after the Welcome") };
    Ok((s, attach))
}

fn offer(listener: &UnixListener, id: u64, capabilities: Vec<String>) -> io::Result<UnixStream> {
    let (mut s, _) = listener.accept()?;
    s.set_read_timeout(Some(NEVER))?;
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
    Ok(s)
}

mod todos;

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
    assert!(timing::poll_until(NEVER, || backend.welcome().client_id == 2));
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
        paused.recv_timeout(NEVER).map_err(io::Error::other)?;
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
    let connected = |id| timing::poll_until(NEVER, || backend.welcome().client_id == id);
    assert!(timing::poll_until(NEVER, || backend.generation().is_none()));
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
fn a_daemon_is_never_sent_a_refresh_or_a_read_report_it_does_not_offer_to_take() -> Result<(), String> {
    for offered in [Vec::new(), vec![USAGE.to_owned(), READ_AT_BOTTOM.to_owned()]] {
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
        let session = SessionId::new("test").map_err(|e| e.to_string())?;
        backend.send(Command::WindowReading { key: "main#1".into(), session, at_bottom: true, seen_ms: 5 });
        backend.send(Command::LoadSettings);
        backend.ping()?;
        backend.detach();
        let (attach, heard) = server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())?;
        assert_eq!(attach.capabilities, desktop_capabilities(), "this desktop declares its wire capabilities");
        let refreshes = heard.iter().filter(|c| matches!(c, Command::RefreshUsage { .. })).count();
        assert_eq!(refreshes, usize::from(!offered.is_empty()), "offered {offered:?}: heard {heard:?}");
        let reports = heard.iter().filter(|c| matches!(c, Command::WindowReading { .. })).count();
        assert_eq!(reports, usize::from(!offered.is_empty()), "offered {offered:?}: heard {heard:?}");
        assert!(heard.iter().any(|c| matches!(c, Command::LoadSettings)), "the rest still goes: {heard:?}");
    }
    Ok(())
}

/// The name alone would end an older daemon's connection.
#[test]
fn a_daemon_is_never_sent_opencodes_name_unless_it_offers_to_take_it() -> Result<(), String> {
    use ccm_domain::{Provider, backend::ChatCommand};
    for offered in [vec![USAGE.to_owned()], vec![USAGE.to_owned(), OPENCODE.to_owned()]] {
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
        let session = SessionId::new("test").map_err(|e| e.to_string())?;
        let choose = |provider| {
            let command = ChatCommand::SetProvider { provider };
            Command::Chat { session: session.clone(), window: "main#1".into(), command }
        };
        let of = |provider| [choose(provider), Command::RefreshUsage { provider: Some(provider) }];
        let every = Command::RefreshUsage { provider: None };
        let tab = Command::ChooseProvider { provider: Provider::Codex };
        for command in [tab.clone()].into_iter().chain(of(Provider::OpenCode)).chain(of(Provider::Codex)).chain([every.clone()]) {
            backend.send(command);
        }
        backend.ping()?;
        backend.detach();
        let heard = server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())?;
        let named = if offered.len() > 1 { [vec![tab], of(Provider::OpenCode).to_vec()].concat() } else { Vec::new() };
        assert_eq!(heard, [named, of(Provider::Codex).to_vec(), vec![every]].concat(), "offered {offered:?}");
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

#[test]
fn a_command_an_older_daemon_cannot_decode_goes_as_one_it_can() -> Result<(), String> {
    let session = SessionId::new("test").map_err(|e| e.to_string())?;
    let chat = |command| Command::Chat { session: session.clone(), window: "main#1".into(), command };
    let creates = Command::Composer(ComposerCommand::SetCreation { key: "lazy:dev".into(), id: Some("c1".into()) });
    let image = ccm_domain::backend::chat::ImageAttachment { media_type: "image/png".into(), base64: "iVBORw0K".into() };
    let writes = Command::WriteStashBlob { blob: "a.png".into(), image };
    let archives = Command::Meta(MetaCommand::SetArchived { sessions: vec![session.clone()], at_ms: Some(1) });
    let asked = vec![chat(ChatCommand::CloseIdle), writes, creates, archives];
    // An image it has nowhere to keep is not sent at all.
    let (composer, meta) = (Command::Composer(ComposerCommand::Load), Command::Meta(MetaCommand::Load));
    let older = vec![chat(ChatCommand::Close { force: false }), composer, meta];
    let newer = vec![CLOSE_IDLE.into(), CREATIONS.into(), PROMPT_STASH.into(), ARCHIVE.into()];
    for (offered, sent) in [(Vec::<String>::new(), older), (newer, asked.clone())] {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let runtime = dir.path().join("run");
        crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
        let path = runtime.join("test.sock");
        let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
        let server = std::thread::spawn(move || -> io::Result<Vec<Command>> {
            let (mut s, _) = accept_offering(&listener, 1, offered)?;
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
        asked.iter().for_each(|command| backend.send(command.clone()));
        backend.ping()?;
        backend.detach();
        let heard = server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())?;
        assert_eq!(heard, sent);
    }
    Ok(())
}

fn rename(ask: u64) -> Command {
    use ccm_domain::backend::ProjectAction;
    let action = ProjectAction::Rename { workspace: "id".into(), name: "Name".into() };
    Command::Projects(ProjectsCommand::Act { ask, action })
}

/// The asks `events` refuse, in order.
fn refused(events: &[Event]) -> Vec<u64> {
    use ccm_domain::backend::ProjectActionOutcome;
    let of = |e: &Event| match e {
        Event::ProjectAction { ask, outcome: ProjectActionOutcome::Failed { .. } } => Some(*ask),
        _ => None,
    };
    events.iter().filter_map(of).collect()
}

#[test]
fn a_project_action_with_no_answer_to_come_is_refused_under_its_ask() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let runtime = dir.path().join("run");
    crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
    let path = runtime.join("test.sock");
    let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
    let server = std::thread::spawn(move || -> io::Result<()> {
        let (mut first, attach) = accept_offering(&listener, 1, vec![PROJECTS.into()])?;
        assert!(attach.capabilities.iter().any(|c| c == PROJECTS));
        let mut asked = || -> io::Result<u64> {
            match framing::read(&mut first)? {
                ClientFrame::Command { op_id, command } if matches!(command.0, Command::Projects(_)) => Ok(op_id),
                other => panic!("{other:?}"),
            }
        };
        let (_, failing, _) = (asked()?, asked()?, asked()?);
        let done = Event::ProjectAction { ask: 1, outcome: ccm_domain::backend::ProjectActionOutcome::Done };
        framing::write(&mut first, &ServerFrame::Event { operation: None, event: Box::new(WireEvent(done)) })?;
        framing::write(&mut first, &ServerFrame::Error { op_id: Some(failing), message: "too large".into() })?;
        drop(first);
        let mut second = accept(&listener, 2)?;
        loop {
            match framing::read(&mut second)? {
                ClientFrame::Ping(nonce) => framing::write(&mut second, &ServerFrame::Pong(nonce))?,
                ClientFrame::Detach => return framing::write(&mut second, &ServerFrame::Detached),
                other => panic!("an older daemon was sent {other:?}"),
            }
        }
    });
    let attach = Attach { local_preferences: true, ..Default::default() };
    let backend = DaemonBackend::connect(&LocalSocketTransport(path), "test".into(), attach)?;
    (1..=3).for_each(|ask| backend.send(rename(ask)));
    assert!(timing::poll_until(NEVER, || backend.welcome().client_id == 2));
    backend.ping()?;
    let events = backend.drain();
    assert_eq!(refused(&events), [2, 3], "the answered one is settled: {events:?}");
    assert!(!events.iter().any(|e| matches!(e, Event::Failed { .. })), "each says so once: {events:?}");

    let mut incompatible = backend.welcome();
    incompatible.capabilities = vec!["projects".into(), "projects_v2".into()];
    let endpoint = Endpoint::Local(Arc::new(LocalSocketTransport(dir.path().join("unused"))));
    for previous in [None, Some(backend.welcome())] {
        let failure = endpoint.verify(&incompatible, previous.as_ref()).unwrap_err();
        assert!(failure.message.contains(PROJECTS));
    }
    backend.detach();
    server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())
}

/// The automation asks `events` refuse, in order.
fn unworked(events: &[Event]) -> Vec<u64> {
    use ccm_domain::backend::automations::AutomationOutcome;
    let of = |e: &Event| match e {
        Event::AutomationAction { ask, outcome: AutomationOutcome::Failed { .. } } => Some(*ask),
        _ => None,
    };
    events.iter().filter_map(of).collect()
}

#[test]
fn a_dropped_connection_fails_an_automation_action_and_an_older_daemon_is_sent_none() -> Result<(), String> {
    use ccm_domain::backend::{AutomationsCommand, ProjectAction, automations::AutomationAction};
    let act = |ask| Command::Automations(AutomationsCommand::Act { ask, action: AutomationAction::Pause { automation: "a".into() } });
    let project = |ask, action| Command::Projects(ProjectsCommand::Act { ask, action });
    let create = ProjectAction::CreateWorkspace { space: "dev".into(), repo: None, automation: true, creation: None };
    let archive = ProjectAction::Archive { workspace: "a".into(), force: false, pause: true };
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let runtime = dir.path().join("run");
    crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
    let path = runtime.join("test.sock");
    let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
    let server = std::thread::spawn(move || -> io::Result<()> {
        let (mut first, attach) = accept_offering(&listener, 1, vec![PROJECTS.into(), AUTOMATIONS.into()])?;
        assert!(attach.capabilities.iter().any(|c| c == AUTOMATIONS));
        let sent = framing::read(&mut first)?;
        assert!(matches!(&sent, ClientFrame::Command { command, .. } if matches!(command.0, Command::Automations(_))), "{sent:?}");
        drop(first);
        let (mut second, _) = accept_offering(&listener, 2, vec![PROJECTS.into()])?;
        loop {
            match framing::read(&mut second)? {
                ClientFrame::Ping(nonce) => framing::write(&mut second, &ServerFrame::Pong(nonce))?,
                ClientFrame::Detach => return framing::write(&mut second, &ServerFrame::Detached),
                other => panic!("an older daemon was sent {other:?}"),
            }
        }
    });
    let attach = Attach { local_preferences: true, ..Default::default() };
    let backend = DaemonBackend::connect(&LocalSocketTransport(path), "test".into(), attach)?;
    backend.send(act(1));
    assert!(timing::poll_until(NEVER, || backend.welcome().client_id == 2));
    backend.ping()?;
    assert_eq!(unworked(&backend.drain()), [1], "an action is never sent twice");
    backend.send(act(2));
    backend.send(Command::Automations(AutomationsCommand::Load));
    backend.send(project(3, create));
    backend.send(project(4, archive));
    backend.ping()?;
    let events = backend.drain();
    assert_eq!((unworked(&events), refused(&events), events.len()), (vec![2], vec![3, 4], 3), "{events:?}");
    backend.detach();
    server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())
}

#[test]
fn a_new_session_is_asked_for_again_until_it_is_answered() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let runtime = dir.path().join("run");
    crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
    let path = runtime.join("test.sock");
    let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
    let (received, answered) = std::sync::mpsc::channel::<()>();
    let server = std::thread::spawn(move || -> io::Result<()> {
        // The first connection drops with the ask in hand, the second once its answer has arrived.
        for id in 1..=2 {
            let mut socket = accept(&listener, id)?;
            let ask = loop {
                match framing::read(&mut socket)? {
                    ClientFrame::Command { command, .. } => match command.0 {
                        Command::NewSession { cwd, ask } => break (cwd, ask),
                        other => panic!("unexpected {other:?}"),
                    },
                    ClientFrame::Ping(nonce) => framing::write(&mut socket, &ServerFrame::Pong(nonce))?,
                    other => panic!("unexpected {other:?}"),
                }
            };
            assert_eq!(ask, ("/work".to_owned(), 7));
            if id == 2 {
                let session = SessionId::new("made").map_err(io::Error::other)?;
                let event = Event::SessionCreated { session, cwd: ask.0, branch: None, ask: ask.1 };
                framing::write(&mut socket, &ServerFrame::Event { operation: None, event: Box::new(WireEvent(event)) })?;
                answered.recv().map_err(io::Error::other)?;
            }
        }
        let mut third = accept(&listener, 3)?;
        loop {
            match framing::read(&mut third)? {
                ClientFrame::Ping(nonce) => framing::write(&mut third, &ServerFrame::Pong(nonce))?,
                ClientFrame::Detach => return framing::write(&mut third, &ServerFrame::Detached),
                other => panic!("an answered ask went out again: {other:?}"),
            }
        }
    });
    let backend = DaemonBackend::connect(&LocalSocketTransport(path), "test".into(), Attach::default())?;
    backend.send(Command::NewSession { cwd: "/work".into(), ask: 7 });
    let made = || backend.drain().into_iter().filter(|e| matches!(e, Event::SessionCreated { ask: 7, .. })).count();
    assert!(timing::poll_until(NEVER, || made() == 1));
    received.send(()).map_err(|e| e.to_string())?;
    assert!(timing::poll_until(NEVER, || backend.welcome().client_id == 3));
    backend.ping()?;
    assert_eq!(made(), 0);
    backend.detach();
    server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())
}

#[test]
fn a_new_session_no_daemon_will_answer_says_so() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let runtime = dir.path().join("run");
    crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
    let path = runtime.join("test.sock");
    let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
    let server = std::thread::spawn(move || -> io::Result<()> {
        let mut first = accept(&listener, 1)?;
        let _: ClientFrame = framing::read(&mut first)?;
        drop(first);
        // Another protocol's daemon took the socket over.
        let (mut second, _) = listener.accept()?;
        let mut prefix = [0; 8];
        second.read_exact(&mut prefix)?;
        let _: ClientFrame = framing::read(&mut second)?;
        framing::write(&mut second, &ServerFrame::Error { op_id: None, message: "other protocol".into() })
    });
    let ask = |ask| Command::NewSession { cwd: "/work".into(), ask };
    let backend = DaemonBackend::connect(&LocalSocketTransport(path), "test".into(), Attach::default())?;
    backend.send(ask(1));
    assert!(timing::poll_until(NEVER, || lock(&backend.shared.state).refused));
    let failed = |events: Vec<Event>| events.iter().filter(|e| matches!(e, Event::Failed { .. })).count();
    assert_eq!(failed(backend.drain()), 1, "the ask under way");
    backend.send(ask(2));
    assert_eq!(failed(backend.drain()), 1, "and one made since");
    server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())
}

#[test]
fn a_new_session_asked_for_while_disconnected_waits_for_the_connection() {
    let ask = || ClientFrame::Command { op_id: 1, command: Box::new(WireCommand(Command::NewSession { cwd: "/work".into(), ask: 7 })) };
    let offline = unconnected(MachineStatus::Offline { last_seen_ms: None, reason: "gone".into() }, 4);
    offline.shared.queue(ask());
    assert!(offline.drain().is_empty());
    let again = lock(&offline.shared.state).replay.commands(&[], 0);
    assert!(matches!(again.as_slice(), [Command::NewSession { cwd, ask: 7 }] if cwd == "/work"), "{again:?}");
    lock(&offline.shared.state).ended = true;
    offline.shared.queue(ask());
    assert!(matches!(offline.drain().as_slice(), [Event::Failed { .. }]), "no connection is coming");
}

#[test]
fn a_project_action_sent_while_disconnected_is_refused_at_once() {
    let offline = unconnected(MachineStatus::Offline { last_seen_ms: None, reason: "gone".into() }, 4);
    offline.shared.queue(ClientFrame::Command { op_id: 1, command: Box::new(WireCommand(rename(9))) });
    let events = offline.drain();
    assert_eq!((refused(&events), events.len()), (vec![9], 1), "{events:?}");
}

/// A fork under ask 5 and a title under ask 6, both of session `s`.
fn asks() -> Result<[Command; 2], String> {
    let session = SessionId::new("s").map_err(|e| format!("{e:?}"))?;
    Ok([
        Command::Fork { session: session.clone(), at_message: "m".into(), ask: 5 },
        Command::RegenerateTitle { session, ask: 6, automatic: false },
    ])
}

/// Whether `events` are exactly the fork's and the title's refusals.
fn both_refused(events: &[Event]) -> bool {
    matches!(
        events,
        [Event::Forked { ask: 5, made: Err(_), .. }, Event::TitleRegenerated { ask: 6, title: Err(_), .. }]
            | [Event::TitleRegenerated { ask: 6, title: Err(_), .. }, Event::Forked { ask: 5, made: Err(_), .. }]
    )
}

#[test]
fn a_fork_or_title_with_no_answer_to_come_is_refused_under_its_ask() -> Result<(), String> {
    let offline = unconnected(MachineStatus::Offline { last_seen_ms: None, reason: "gone".into() }, 4);
    asks()?.into_iter().for_each(|command| offline.send(command));
    let events = offline.drain();
    assert!(both_refused(&events), "asked while disconnected: {events:?}");

    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let runtime = dir.path().join("run");
    crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
    let path = runtime.join("test.sock");
    let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
    let server = std::thread::spawn(move || -> io::Result<()> {
        let mut first = accept(&listener, 1)?;
        for _ in 0..2 {
            assert!(matches!(framing::read(&mut first)?, ClientFrame::Command { .. }));
        }
        drop(first);
        let mut second = accept(&listener, 2)?;
        loop {
            match framing::read(&mut second)? {
                ClientFrame::Ping(nonce) => framing::write(&mut second, &ServerFrame::Pong(nonce))?,
                ClientFrame::Detach => return framing::write(&mut second, &ServerFrame::Detached),
                other => panic!("neither goes out twice: {other:?}"),
            }
        }
    });
    let backend = DaemonBackend::connect(&LocalSocketTransport(path), "test".into(), Attach::default())?;
    asks()?.into_iter().for_each(|command| backend.send(command));
    assert!(timing::poll_until(NEVER, || backend.welcome().client_id == 2));
    backend.ping()?;
    let events: Vec<Event> =
        backend.drain().into_iter().filter(|e| matches!(e, Event::Forked { .. } | Event::TitleRegenerated { .. })).collect();
    assert!(both_refused(&events), "the connection died before an answer: {events:?}");
    backend.detach();
    server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())
}

#[test]
fn what_was_read_while_disconnected_reaches_the_daemon_after_its_window_moved_on() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let runtime = dir.path().join("run");
    crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
    let path = runtime.join("test.sock");
    let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
    let (resume, paused) = mpsc::channel::<()>();
    let (first_mark, second_mark) = (id("read")?, id("closed-on")?);
    let marks = BTreeMap::from([(first_mark.clone(), 9), (second_mark.clone(), 11)]);
    let holds = marks.clone();
    let server = std::thread::spawn(move || -> io::Result<Vec<Command>> {
        drop(accept_offering(&listener, 1, vec![READ_AT_BOTTOM.into()])?);
        paused.recv_timeout(NEVER).map_err(io::Error::other)?;
        let (mut second, _) = accept_offering(&listener, 2, vec![READ_AT_BOTTOM.into()])?;
        let mut heard = Vec::new();
        loop {
            match framing::read(&mut second)? {
                ClientFrame::Command { command, .. } => heard.push(command.0),
                ClientFrame::Ping(nonce) => {
                    framing::write(&mut second, &ServerFrame::Viewed(holds.clone()))?;
                    framing::write(&mut second, &ServerFrame::Pong(nonce))?;
                }
                ClientFrame::Detach => {
                    framing::write(&mut second, &ServerFrame::Detached)?;
                    return Ok(heard);
                }
                _ => {}
            }
        }
    });
    let backend = DaemonBackend::connect(&LocalSocketTransport(path), "test".into(), Attach::default())?;
    assert!(timing::poll_until(NEVER, || lock(&backend.shared.state).link.is_none()));
    let (kept, closed) = ("main#1".to_owned(), "main#2".to_owned());
    let shows = |key: &String, session: &SessionId| Command::WindowShows { key: key.clone(), session: Some(session.clone()) };
    let read = |key: &String, session: &SessionId, seen_ms| {
        backend.send(Command::WindowOpened { key: key.clone(), window_number: None });
        backend.send(shows(key, session));
        backend.send(Command::WindowReading { key: key.clone(), session: session.clone(), at_bottom: true, seen_ms });
    };
    read(&kept, &first_mark, 9);
    read(&closed, &second_mark, 11);
    let now = id("now")?;
    backend.send(shows(&kept, &now));
    backend.send(Command::WindowClosed { key: closed });
    resume.send(()).map_err(|e| e.to_string())?;
    assert!(timing::poll_until(NEVER, || backend.welcome().client_id == 2));
    backend.ping()?;
    assert!(timing::poll_until(NEVER, || backend.viewed() == marks));
    let again = lock(&backend.shared.state).replay.commands(&[READ_AT_BOTTOM.into()], 0);
    assert!(!again.iter().any(|c| matches!(c, Command::WindowReading { .. })), "the daemon holds them now: {again:?}");
    backend.detach();
    let heard = server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())?;
    let said: Vec<(SessionId, i64)> = heard
        .iter()
        .filter_map(|c| match c {
            Command::WindowReading { session, at_bottom: false, seen_ms, .. } => Some((session.clone(), *seen_ms)),
            _ => None,
        })
        .collect();
    assert_eq!(said.into_iter().collect::<BTreeMap<_, _>>(), marks);
    let last = heard.iter().rev().find(|c| matches!(c, Command::WindowShows { .. }));
    assert_eq!(last, Some(&shows(&kept, &now)), "the window ends on what it shows: {heard:?}");
    Ok(())
}

fn id(session: &str) -> Result<SessionId, String> {
    SessionId::new(session).map_err(|e| e.to_string())
}

/// An archive held while the machine was away goes out once it connects, which may be the first the app hears that its
/// daemon is older.
#[test]
fn an_archive_an_older_daemon_cannot_take_is_refused_by_the_machines_name_and_an_unarchive_goes_quietly() -> Result<(), String> {
    let session = SessionId::new("test").map_err(|e| e.to_string())?;
    let archive = |at_ms| Command::Meta(MetaCommand::SetArchived { sessions: vec![session.clone()], at_ms });
    for (at_ms, told) in [(Some(1), vec!["This Mac runs an older ccm that cannot archive: update it first".to_owned()]), (None, vec![])] {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let runtime = dir.path().join("run");
        crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
        let path = runtime.join("test.sock");
        let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
        let server = std::thread::spawn(move || -> io::Result<Vec<Command>> {
            let (mut s, _) = accept_offering(&listener, 1, Vec::new())?;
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
        backend.send(archive(at_ms));
        backend.ping()?;
        let said = backend.drain_with_operations().into_iter().filter_map(|(_, e)| match e {
            Event::Failed { what, error } if what == "archive" => Some(error),
            _ => None,
        });
        assert_eq!(said.collect::<Vec<_>>(), told);
        backend.detach();
        let heard = server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())?;
        assert_eq!(heard, [Command::Meta(MetaCommand::Load)], "the stored document takes back what the window showed");
    }
    Ok(())
}
