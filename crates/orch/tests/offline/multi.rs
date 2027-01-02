use crate::{NEVER, Rig, script, verbs};
use ccm_core::{
    Backend, MultiBackend,
    multi::{ConnectError, Timing, TransportConnector},
    persist::ConfigStore,
    transport::{DaemonBackend, LocalSocketTransport, Transport, framing},
};
use ccm_domain::{
    backend::{
        ComposerCommand, MetaCommand,
        chat::*,
        wire::{Attach, ClientFrame},
    },
    *,
};
use std::{
    fs,
    io::{self, Write},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

const ID: &str = "12341234-0000-4000-8000-000000000001";
fn config(rig: &Rig) -> ConfigStore {
    ConfigStore::new(rig.cfg.config_dir.join("config.json"))
}
fn target(label: &str) -> MachineConfig {
    MachineConfig {
        id: None,
        label: label.into(),
        ssh_target: label.into(),
        ccm_path: None,
        enabled: true,
    }
}
fn pair() -> (Rig, Rig) {
    let local = Rig::start();
    let remote = Rig::start();
    let mut settings = config(&local).load();
    settings.machines = vec![target("Linux"), target("offline")];
    config(&local).save(settings).unwrap();
    for rig in [&local, &remote] {
        verbs::claude_session_file(&rig.cfg, &rig.work(), ID);
        fs::create_dir_all(rig.cfg.home.as_ref().unwrap()).unwrap();
    }
    (local, remote)
}

fn sockets(remote: &Rig) -> Arc<dyn TransportConnector> {
    let path = remote.socket();
    Arc::new(move |m: &MachineConfig| {
        if m.label == "offline" {
            return Err(ConnectError::from("no route".to_string()));
        }
        LocalSocketTransport(path.clone())
            .open()
            .map_err(|e| e.to_string().into())
    })
}
struct Desktop {
    backend: MultiBackend,
    events: Vec<(MachineId, Event)>,
    rx: mpsc::Receiver<()>,
}
impl Desktop {
    fn new(local: &Rig, connector: Arc<dyn TransportConnector>) -> Self {
        Self::at(local, connector, 100_000)
    }
    /// The desktop whose clock stands at `now_ms`, where a rig's starts at 0.
    fn at(local: &Rig, connector: Arc<dyn TransportConnector>, now_ms: i64) -> Self {
        let daemon = DaemonBackend::connect(
            &LocalSocketTransport(local.socket()),
            "app".into(),
            Attach {
                local_preferences: true,
                ..Default::default()
            },
        )
        .unwrap();
        let timing = Timing {
            now: Arc::new(move || now_ms),
            delay: Arc::new(|_| Duration::from_millis(100)),
            probe_timeout: Duration::from_millis(80),
        };
        let backend = MultiBackend::with_timing(
            daemon,
            local.dir.path().join("cache"),
            connector,
            timing,
            Arc::new(|_| -420),
        )
        .unwrap();
        let (tx, rx) = mpsc::channel();
        backend.add_waker(Arc::new(move || {
            tx.send(()).ok();
        }));
        Self {
            backend,
            rx,
            events: vec![],
        }
    }
    fn poll(&mut self) {
        for e in self.backend.drain() {
            match e {
                Event::MachineEvent {
                    machine, payload, ..
                } => self.events.push((machine, payload.0)),
                event => self.events.push((MachineId::Local, event)),
            }
        }
    }
    fn until(&mut self, id: &MachineId, test: impl Fn(&Event) -> bool) -> Event {
        let deadline = std::time::Instant::now() + NEVER;
        loop {
            self.poll();
            if let Some(index) = self.events.iter().position(|(m, e)| m == id && test(e)) {
                return self.events.remove(index).1;
            }
            if self
                .rx
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .is_err()
                || std::time::Instant::now() >= deadline
            {
                panic!("missing {id:?} event: {:?}", self.events);
            }
        }
    }
    fn online(&mut self) -> MachineId {
        let Event::Machine(m)=self.until(&MachineId::Local,|e|matches!(e,Event::Machine(m) if m.label=="Linux" && matches!(m.status,MachineStatus::Connected{..})))else{panic!()};
        assert!(
            matches!(m.status,MachineStatus::Connected{clock_offset_ms,..} if clock_offset_ms.abs_diff(-100_000)<1000)
        );
        m.id.unwrap()
    }
    fn search(&mut self, query: &str) -> Vec<MachineId> {
        self.backend.send(Command::GlobalFind {
            query: query.into(),
            page: 0,
        });
        let Event::FindResults(page) = self.until(
            &MachineId::Local,
            |e| matches!(e,Event::FindResults(p) if p.query==query),
        ) else {
            panic!()
        };
        page.hits.into_iter().map(|hit| hit.machine).collect()
    }
}

/// The session's row, its turns and its read mark agree on this Mac's clock, and the remote (`offset` ahead) stores the
/// mark on its own.
fn reads_on_one_clock(app: &mut Desktop, remote: &Rig, id: &MachineId, offset: i64) {
    let session = SessionId::new(ID).unwrap();
    let Event::Sessions(rows) = app.until(
        id,
        |e| matches!(e,Event::Sessions(rows) if rows.iter().any(|r|r.id==session)),
    ) else {
        panic!()
    };
    let last = rows.iter().find(|r| r.id == session).unwrap();
    let last = last.last_event_ms.unwrap();
    let skew = last - WRITTEN_MS + offset;
    assert!(skew.abs() < 1000, "the row is {skew} ms off");
    app.backend.send_to(
        id,
        Command::OpenTranscript {
            view: 7,
            session: session.clone(),
            branch: None,
        },
    );
    let Event::Transcript { transcript, .. } =
        app.until(id, |e| matches!(e, Event::Transcript { view: 7, .. }))
    else {
        panic!()
    };
    let reply = transcript.turns.last().unwrap();
    assert_eq!(reply.at_ms, Some(last), "the turn and its row agree");
    let backend::transcript::TurnKind::Assistant { block_times, .. } = &reply.kind else {
        panic!("{reply:?}")
    };
    assert_eq!(block_times, &[Some(last)]);

    let key = "main#1".to_owned();
    app.backend.send(Command::WindowOpened {
        key: key.clone(),
        window_number: None,
    });
    for command in [
        Command::WindowShows {
            key: key.clone(),
            session: Some(session.clone()),
        },
        Command::WindowReading {
            key,
            session: session.clone(),
            at_bottom: false,
            seen_ms: last,
        },
    ] {
        app.backend.send_to(id, command);
    }
    let read = || app.backend.viewed_on(id).get(&session).copied();
    assert!(ccm_core::timing::poll_until(NEVER, || read() == Some(last)));
    let file = fs::read(remote.cfg.config_dir.join("viewed.json")).unwrap();
    let stored: std::collections::BTreeMap<String, i64> = serde_json::from_slice(&file).unwrap();
    assert_eq!(
        stored[ID], WRITTEN_MS,
        "converted once, back to the remote's"
    );
}

/// When `verbs::claude_session_file` says its turns were written.
const WRITTEN_MS: i64 = 1_797_156_000_000;

/// Reads a remote whose clock is `offset` ahead of the desktop's.
fn read_across_clocks(offset: i64) {
    let (local, remote) = pair();
    let mut app = Desktop::at(&local, sockets(&remote), -offset);
    let Event::Machine(online) = app.until(&MachineId::Local, |e| {
        matches!(e, Event::Machine(m) if m.label == "Linux" && matches!(m.status, MachineStatus::Connected { .. }))
    }) else {
        panic!()
    };
    reads_on_one_clock(&mut app, &remote, &online.id.unwrap(), offset);
}

#[test]
fn a_remote_whose_clock_is_ahead_reads_on_this_macs() {
    read_across_clocks(400_000);
}

#[test]
fn a_remote_whose_clock_is_behind_reads_on_this_macs() {
    read_across_clocks(-400_000);
}

#[test]
fn documents_are_machine_scoped_and_cached_without_upload_on_restart() {
    let (local, remote) = pair();
    let stale = config(&local).peek();
    let mut app = Desktop::new(&local, sockets(&remote));
    let id = app.online();
    let session = SessionId::new(ID).unwrap();
    for (machine, text) in [(&id, "remote"), (&MachineId::Local, "local")] {
        app.until(
            machine,
            |e| matches!(e,Event::Sessions(rows) if rows.iter().any(|r|r.id==session)),
        );
        app.backend.send_to(
            machine,
            Command::Meta(MetaCommand::SetNote {
                session: session.clone(),
                note: Some(text.into()),
            }),
        );
        app.backend.send_to(
            machine,
            Command::Composer(ComposerCommand::SetDraft {
                key: ID.into(),
                text: text.into(),
                attachments: Vec::new(),
            }),
        );
        let mut settings = stale.sessions.clone();
        settings.agy.binary_path = text.into();
        app.backend
            .send_to(machine, Command::SaveSessions(settings));
        app.until(machine,|e|matches!(e,Event::Meta{doc,..} if doc.sessions.get(ID).and_then(|m|m.note.as_deref())==Some(text)));
        app.until(machine,|e|matches!(e,Event::Composer{doc,..} if doc.drafts.get(ID).is_some_and(|d|d.text==text)));
        app.until(
            machine,
            |e| matches!(e,Event::Settings(s) if s.sessions.agy.binary_path==text),
        );
    }
    let (_, host) = remote.spawn(Provider::Claude, None);
    host.say(ChatEvent::Info {
        info: ChatInfo {
            provider: Provider::Claude,
            version: Some("scripted".into()),
            ..Default::default()
        },
    });
    app.until(
        &id,
        |e| matches!(e,Event::ProviderInfo{info} if info.version.as_deref()==Some("scripted")),
    );
    host.turn_ended("done");
    let mut device = stale.device;
    device.theme = "light".into();
    app.backend.send(Command::SaveDevice(device));
    app.until(
        &MachineId::Local,
        |e| matches!(e,Event::Settings(s) if s.theme=="light"),
    );
    let saved = config(&local).peek();
    assert_eq!(id, MachineId::Remote(saved.machines[0].id.clone().unwrap()));
    assert_eq!(saved.sessions.agy.binary_path, "local");
    assert_eq!(config(&remote).peek().sessions.agy.binary_path, "remote");
    assert!(config(&remote).peek().machines.is_empty());
    assert_ne!(config(&remote).peek().theme, "light");
    app.backend.detach();
    drop(app);
    let mut offline = Desktop::new(
        &local,
        Arc::new(|_: &MachineConfig| Err("down".to_string().into())),
    );
    offline.poll();
    let cached = |f: fn(&Event) -> bool| offline.events.iter().any(|(m, e)| m == &id && f(e));
    assert!(cached(
        |e| matches!(e,Event::Meta{doc,..} if doc.sessions[ID].note.as_deref()==Some("remote"))
    ));
    assert!(cached(
        |e| matches!(e,Event::Composer{doc,..} if doc.drafts[ID].text=="remote")
    ));
    assert!(cached(
        |e| matches!(e,Event::Sessions(rows) if rows[0].id.as_str()==ID)
    ));
    assert!(cached(
        |e| matches!(e,Event::ProviderInfo{info} if info.version.as_deref()==Some("scripted"))
    ));
    let snapshot = &offline.backend.machines()[1];
    assert_eq!(snapshot.last_seen_ms, Some(100_000));
    assert_eq!(
        snapshot.home.as_deref(),
        remote.cfg.home.as_ref().unwrap().to_str()
    );
    assert_eq!(offline.search("earlier"), [MachineId::Local]);
}

#[test]
fn directory_and_image_requests_use_the_right_home() {
    let (local, remote) = pair();
    let home = remote.cfg.home.as_ref().unwrap();
    fs::create_dir_all(home.join("zzz")).unwrap();
    fs::create_dir_all(home.join("aaa/.git")).unwrap();
    fs::write(home.join("aaa/.git/HEAD"), "ref: refs/heads/topic\n").unwrap();
    fs::write(home.join("pic.png"), "remote").unwrap();
    let mac = local.cfg.home.as_ref().unwrap();
    fs::write(mac.join("pic.png"), "mac").unwrap();
    fs::write(mac.join("mac.png"), "secret").unwrap();
    let mut app = Desktop::new(&local, sockets(&remote));
    let id = app.online();
    for path in ["~", "~/missing"] {
        app.backend
            .send_to(&id, Command::ListDirs { path: path.into() });
    }
    let Event::DirListing {
        listing: Ok(list), ..
    } = app.until(&id, |e| matches!(e,Event::DirListing{path,..} if path=="~"))
    else {
        panic!()
    };
    assert_eq!(
        list.entries
            .iter()
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>(),
        ["aaa", "zzz"]
    );
    assert!(list.entries[0].is_git);
    assert_eq!(list.entries[0].branch.as_deref(), Some("topic"));
    app.until(&id, |e| {
        matches!(
            e,
            Event::DirListing {
                listing: Err(_),
                ..
            }
        )
    });
    app.backend.send_to(
        &id,
        Command::ReadAttachment {
            path: "~/pic.png".into(),
        },
    );
    app.backend.send_to(
        &id,
        Command::ReadImage {
            path: "~/pic.png".into(),
        },
    );
    app.backend.send_to(
        &id,
        Command::ReadImage {
            path: "~/mac.png".into(),
        },
    );
    app.until(
        &MachineId::Local,
        |e| matches!(e,Event::AttachmentRead{read:Ok(a),..} if a.base64=="bWFj"),
    );
    app.until(
        &id,
        |e| matches!(e,Event::ImageRead{read:Ok(a),..} if a.base64=="cmVtb3Rl"),
    );
    app.until(&id,|e|matches!(e,Event::ImageRead{read:Err(error),path} if error=="not_found" && path=="~/mac.png"));
}

#[test]
fn concurrent_find_resolves_viewer_dates_and_keeps_identical_ids_distinct() {
    let (local, remote) = pair();
    let mut app = Desktop::new(&local, sockets(&remote));
    let id = app.online();
    // The remote's clock runs 100 s behind this desktop's, so its copy of the 03:00 reply happened at 03:01:40 here.
    assert_eq!(
        app.search("earlier after:2026-12-13T03:00 before:2026-12-13T03:01"),
        [MachineId::Local]
    );
    assert_eq!(
        app.search("earlier after:2026-12-13T03:01 before:2026-12-13T03:02"),
        std::slice::from_ref(&id)
    );
    assert!(app.search("earlier before:2026-12-13T03:00").is_empty());
    assert_eq!(app.search("host:\"This Mac\" earlier"), [MachineId::Local]);
    assert_eq!(app.search("machine:linux earlier"), [id]);
    assert!(app.search("machine:offline earlier").is_empty());
}

#[test]
fn a_different_destination_never_receives_attach_or_commands() {
    let (local, remote) = pair();
    let mut settings = config(&local).load();
    settings.machines[0].id = Some(ID.into());
    config(&local).save(settings).unwrap();
    let mut app = Desktop::new(&local, sockets(&remote));
    app.until(&MachineId::Local,|e|matches!(e,Event::Machine(m) if matches!(m.status,MachineStatus::Error{kind:MachineErrorKind::IdentityMismatch,..})));
    assert_eq!(app.search("earlier"), [MachineId::Local]);
    assert_eq!(config(&local).peek().machines[0].id.as_deref(), Some(ID));
}

struct DropProbe {
    writer: Box<dyn Write + Send>,
    buf: Vec<u8>,
}
impl Write for DropProbe {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.buf.extend(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        let buf = std::mem::take(&mut self.buf);
        if !buf.starts_with(framing::PREFACE) {
            match framing::read::<ClientFrame>(&buf[..]) {
                Ok(ClientFrame::Ping(n)) if n != 0 => return Ok(()),
                Ok(ClientFrame::Command { command, .. })
                    if matches!(command.0, Command::FindOnMachine { .. }) =>
                {
                    return Ok(());
                }
                _ => {}
            }
        }
        self.writer.write_all(&buf)?;
        self.writer.flush()
    }
}

#[test]
fn probe_timeout_reopens_the_view_and_snapshots_the_running_host_once() {
    let (local, remote) = pair();
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    let connector = sockets(&remote);
    let mut app = Desktop::new(
        &local,
        Arc::new(move |cfg: &MachineConfig| {
            let mut c = connector.connect(cfg)?;
            if count.fetch_add(1, Ordering::Relaxed) == 0 {
                c.writer = Box::new(DropProbe {
                    writer: c.writer,
                    buf: Vec::new(),
                });
            }
            Ok(c)
        }),
    );
    let machine = app.online();
    let session = SessionId::new(ID).unwrap();
    let window = "main#1".to_string();
    app.backend.send(Command::WindowOpened {
        key: window.clone(),
        window_number: None,
    });
    app.backend.send_to(
        &machine,
        Command::OpenTranscript {
            view: 42,
            session: session.clone(),
            branch: None,
        },
    );
    app.until(
        &machine,
        |e| matches!(e, Event::Transcript { view: 42, transcript } if transcript.machine==machine),
    );
    app.backend.chat(
        &SessionKey {
            machine: machine.clone(),
            id: session,
        },
        window,
        ChatCommand::Send {
            prompt: PromptId("once".into()),
            text: "once".into(),
            images: vec![],
            mode: SendMode::Queue,
        },
    );
    let host = script::next(&remote.started);
    host.handshake(None);
    app.until(&machine,|e|matches!(e,Event::Chat(env) if matches!(env.event,ChatEvent::Run{run:RunState::Running})));
    app.backend.send(Command::GlobalFind {
        query: "earlier".into(),
        page: 0,
    });
    app.backend.wake();
    app.backend.probe_now(&machine);
    app.until(&machine, |e| {
        matches!(
            e,
            Event::Reattached {
                epoch_changed: false
            }
        )
    });
    app.until(
        &machine,
        |e| matches!(e, Event::Transcript { view: 42, transcript } if transcript.machine==machine),
    );
    app.until(&machine,|e|matches!(e,Event::Chat(env) if matches!(&env.event,ChatEvent::Snapshot{snapshot} if snapshot.run==RunState::Running)));
    let Event::FindResults(page) =
        app.until(&MachineId::Local, |e| matches!(e, Event::FindResults(_)))
    else {
        panic!()
    };
    assert_eq!(
        page.hits.len(),
        1,
        "a lost generation cannot keep the local results pending"
    );
    assert_eq!(page.hits[0].machine, MachineId::Local);
    assert_eq!(
        app.search("earlier"),
        [machine, MachineId::Local],
        "newest first on this desktop's clock"
    );
    assert_eq!(attempts.load(Ordering::Relaxed), 2);
    assert_eq!(host.prompts().len(), 1);
    assert!(local.started.try_recv().is_err());
}

#[test]
fn simultaneous_aliases_cannot_pin_the_same_daemon() {
    let (local, remote) = pair();
    let mut settings = config(&local).load();
    settings.machines = vec![target("Alpha"), target("Beta")];
    config(&local).save(settings).unwrap();
    let mut app = Desktop::new(&local, sockets(&remote));
    let terminal = |e: &Event| matches!(e,Event::Machine(m) if m.label!="This Mac" && matches!(m.status,MachineStatus::Connected{..}|MachineStatus::Error{..}));
    let mut results = vec![];
    for _ in 0..2 {
        let Event::Machine(m) = app.until(&MachineId::Local, terminal) else {
            panic!()
        };
        results.push(m);
    }
    let pinned = config(&local).peek().device.machines;
    let winners: Vec<_> = pinned.iter().filter(|m| m.id.is_some()).collect();
    assert_eq!(
        winners.len(),
        1,
        "pinning must serialize identity checks with the config write"
    );
    let winner = winners[0];
    let rejected = results.iter().find(|m| m.label != winner.label).unwrap();
    assert!(
        matches!(&rejected.status,MachineStatus::Error{kind:MachineErrorKind::IdentityMismatch,message} if message.contains(&winner.label)),
        "{rejected:?}"
    );
    assert_eq!(rejected.id, None);
    assert_eq!(
        app.search("earlier"),
        [
            MachineId::Remote(winner.id.clone().unwrap()),
            MachineId::Local
        ],
        "the remote's identical reply is the newer one on this desktop's clock"
    );
}

#[test]
fn duplicate_stored_pins_open_one_connection_and_one_search_source() {
    let (local, remote) = pair();
    let pin = fs::read_to_string(remote.cfg.state_dir.join("machine-id")).unwrap();
    let mut settings = config(&local).load();
    settings.machines = ["Linux", "Alias"]
        .map(|name| MachineConfig {
            id: Some(pin.clone()),
            ..target(name)
        })
        .to_vec();
    config(&local).save(settings).unwrap();
    let mut app = Desktop::new(&local, sockets(&remote));
    assert_eq!(
        app.backend.machines().len(),
        2,
        "only the first enabled entry for a machine ID may route commands"
    );
    let id = app.online();
    assert_eq!(
        app.search("earlier"),
        [id, MachineId::Local],
        "newest first on this desktop's clock"
    );
}

#[test]
fn project_commands_reach_only_this_macs_registry_whatever_machine_they_name() {
    use ccm_domain::backend::{ProjectAction, ProjectActionOutcome, ProjectsCommand};
    use claude_code_manager_core::registry::{RegistryStore, testkit};
    let (local, remote) = pair();
    let store = |rig: &Rig| RegistryStore::new(&rig.cfg.config_dir);
    for (rig, space) in [(&local, "mac"), (&remote, "linux")] {
        testkit::space(&store(rig), space, rig.dir.path()).unwrap();
    }
    let untouched = fs::read(remote.cfg.config_dir.join("registry.json")).unwrap();
    let mut app = Desktop::new(&local, sockets(&remote));
    app.until(
        &MachineId::Local,
        |e| matches!(e, Event::Projects(doc) if doc.spaces.len() == 1 && doc.spaces[0].name == "mac"),
    );
    let id = app.online();
    for (ask, machine) in [(1, &MachineId::Local), (2, &id)] {
        let action = ProjectAction::CreateWorkspace {
            automation: false,
            creation: None,
            repo: None,
            space: "mac".into(),
        };
        app.backend.send_to(
            machine,
            Command::Projects(ProjectsCommand::Act { ask, action }),
        );
        let answer = app.until(
            &MachineId::Local,
            |e| matches!(e, Event::ProjectAction { ask: a, .. } if *a == ask),
        );
        assert!(
            matches!(
                answer,
                Event::ProjectAction {
                    outcome: ProjectActionOutcome::Prepared { .. },
                    ..
                }
            ),
            "{answer:?}"
        );
    }
    app.until(
        &MachineId::Local,
        |e| matches!(e, Event::Projects(doc) if doc.workspaces.len() == 2),
    );
    assert_eq!(store(&local).load().unwrap().workspaces.len(), 2);
    assert_eq!(
        fs::read(remote.cfg.config_dir.join("registry.json")).unwrap(),
        untouched
    );
    app.poll();
    let leaked = |(m, e): &(MachineId, Event)| *m == id && matches!(e, Event::Projects(_));
    assert!(
        !app.events.iter().any(leaked),
        "the remote keeps its registry"
    );
}

#[test]
fn remote_promotion_stays_on_its_machine_and_waiting_uses_the_viewers_clock() {
    let (local, remote) = pair();
    let mut app = Desktop::new(&local, sockets(&remote));
    let machine = app.online();
    let (id, worker) = remote.spawn(Provider::Claude, None);
    let session = worker.spec.session.clone();
    app.backend.send_to(
        &machine,
        Command::Meta(MetaCommand::SetPromoted {
            session: session.clone(),
            promoted: true,
        }),
    );
    app.until(&machine, |e| matches!(e, Event::Meta { doc, .. } if doc.sessions.get(&id).is_some_and(|m| m.promoted)));
    let local_meta =
        ccm_core::persist::MetaStore::new(local.cfg.config_dir.join("session-meta.json"));
    assert!(!local_meta.load().unwrap().doc.sessions.contains_key(&id));
    worker.say(ChatEvent::Run {
        run: RunState::RequiresAction,
    });
    let Event::Activity(hosts) = app.until(&machine, |e| {
        let Event::Activity(hosts) = e else {
            return false;
        };
        hosts
            .iter()
            .any(|h| h.session == session && h.state == SessionState::AwaitingInput)
    }) else {
        panic!()
    };
    let start = hosts
        .iter()
        .find(|h| h.session == session)
        .unwrap()
        .waiting_since_ms
        .unwrap();
    assert!(
        start.abs_diff(100_000) < 1000,
        "wait start {start} must use the desktop clock"
    );
    worker.turn_ended("done");
    app.backend.detach();
}

#[test]
fn todo_snapshots_are_local_and_numbers_belong_to_the_requesting_socket() {
    use ccm_domain::backend::todos::*;
    use claude_code_manager_core::registry::{RegistryStore, testkit};
    let (local, remote) = pair();
    let store = RegistryStore::new(&local.cfg.config_dir);
    testkit::space(&store, "dev", &local.dir.path().join("dev")).unwrap();
    let mut a = Desktop::new(&local, sockets(&remote));
    let mut b = Desktop::new(&local, sockets(&remote));
    let other = a.online();
    let here = MachineId::Local;
    for app in [&mut a, &mut b] {
        app.until(&here, |e| matches!(e,Event::Todos(d) if d.items.is_empty()));
    }
    for (app, title) in [(&a, "first"), (&b, "second")] {
        app.backend.send_to(
            &other,
            Command::Todo {
                ask: 1,
                actor: Default::default(),
                command: Box::new(TodoCommand::Add {
                    parent: None,
                    scope: TodoScope::Space("dev".into()),
                    title: title.into(),
                    body: None,
                    tags: vec![],
                    after: vec![],
                    claim: false,
                }),
            },
        );
    }
    for (app, title) in [(&mut a, "first"), (&mut b, "second")] {
        let Event::TodoResult {
            outcome: TodoOutcome::Saved { id, .. },
            ..
        } = app.until(&here, |e| matches!(e, Event::TodoResult { ask: 1, .. }))
        else {
            panic!()
        };
        assert!(app.events.iter().any(|(_,e)|matches!(e,Event::Todos(d) if d.items.iter().any(|i|i.id==id && i.title==title))));
        app.until(&here, |e| matches!(e,Event::Todos(d) if d.items.len()==2));
        app.poll();
        assert!(
            !app.events
                .iter()
                .any(|(m, e)| matches!(e, Event::TodoResult { .. })
                    || (m != &here && matches!(e, Event::Todos(_))))
        );
        app.backend.shutdown();
    }
    assert!(!remote.cfg.config_dir.join("todos.json").exists());
}
