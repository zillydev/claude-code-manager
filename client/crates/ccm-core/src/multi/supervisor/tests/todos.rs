use super::*;
use ccm_domain::backend::{TodoCommand, TodoOutcome};

#[test]
fn reject_incompatible_local_sockets_before_attach_or_replay() -> Result<(), String> {
    for missing in [PROJECTS, TODOS] {
        for reconnect in [false, true] {
            let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
            let runtime = dir.path().join("run");
            crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
            let path = runtime.join("test.sock");
            let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
            let server = std::thread::spawn(move || -> io::Result<()> {
                if reconnect {
                    let mut first = accept(&listener, 1)?;
                    assert!(matches!(framing::read(&mut first)?, ClientFrame::Command { .. }));
                }
                let mut socket = offer(&listener, 2, desktop_capabilities().into_iter().filter(|c| c != missing).collect())?;
                assert_eq!(socket.read(&mut [0])?, 0, "no Attach or replay when {missing} is absent");
                Ok(())
            });
            let connected = DaemonBackend::connect(
                &LocalSocketTransport(path),
                "test".into(),
                Attach { local_preferences: true, ..Default::default() },
            );
            if reconnect {
                let backend = connected?;
                backend.send(Command::WindowOpened { key: "main#1".into(), window_number: None });
                assert!(timing::poll_until(NEVER, || lock(&backend.shared.state).refused));
                backend.detach();
            } else {
                assert!(connected.err().is_some_and(|e| e.contains(missing)));
            }
            server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[test]
fn uncertain_note_is_refused_once_and_reconnect_loads_the_snapshot() -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let runtime = dir.path().join("run");
    crate::transport::local::prepare_runtime(&runtime).map_err(|e| e.to_string())?;
    let path = runtime.join("test.sock");
    let listener = UnixListener::bind(&path).map_err(|e| e.to_string())?;
    let server = std::thread::spawn(move || -> io::Result<()> {
        let mut first = accept(&listener, 1)?;
        assert!(matches!(framing::read(&mut first)?,ClientFrame::Command{command,..} if matches!(command.0,Command::Todo{ask:7,..})));
        drop(first);
        let (mut second, attach) = accept_offering(&listener, 2, vec![])?;
        assert!(attach.local_preferences && attach.capabilities.iter().any(|c| c == TODOS));
        framing::write(&mut second, &ServerFrame::Event { operation: None, event: Box::new(WireEvent(Event::Todos(Default::default()))) })?;
        loop {
            match framing::read(&mut second)? {
                ClientFrame::Ping(n) => framing::write(&mut second, &ServerFrame::Pong(n))?,
                ClientFrame::Detach => return framing::write(&mut second, &ServerFrame::Detached),
                other => panic!("uncertain write replayed: {other:?}"),
            }
        }
    });
    let backend =
        DaemonBackend::connect(&LocalSocketTransport(path), "test".into(), Attach { local_preferences: true, ..Default::default() })?;
    backend.send(Command::Todo {
        ask: 7,
        actor: Default::default(),
        command: Box::new(TodoCommand::Note { id: "abcdef".into(), text: "once".into() }),
    });
    assert!(timing::poll_until(NEVER, || backend.welcome().client_id == 2));
    backend.ping()?;
    let events = backend.drain();
    assert_eq!(events.iter().filter(|e| matches!(e, Event::TodoResult { ask: 7, outcome: TodoOutcome::Failed { .. } })).count(), 1);
    assert!(events.iter().any(|e| matches!(e, Event::Todos(_))));
    backend.detach();
    server.join().map_err(|_| "server panicked")?.map_err(|e| e.to_string())
}
