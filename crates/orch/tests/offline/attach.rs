//! Duplex and one-line clients share the same driver, journal, clock and session lock.
use crate::{NEVER, Rig, script, send, verbs, wait};
use ccm_core::{
    Backend,
    driver::DriverInput,
    transport::{Connection, DaemonBackend, LocalSocketTransport, Transport, framing},
};
use ccm_domain::{
    Command, Event, Provider, SessionId, SessionState,
    backend::{chat::*, request::*, wire::*},
    usage::UsageUpdate,
};
use claude_code_manager_orch::{
    lock,
    protocol::{Request, Response, State, Wake},
};
use std::collections::VecDeque;
use std::io::{self, Read};
use std::sync::{Arc, Mutex, mpsc};

pub mod workspace;

pub struct Ui {
    pub backend: DaemonBackend,
    queue: VecDeque<Event>,
    wake: mpsc::Receiver<()>,
}
impl Ui {
    pub fn open(rig: &Rig, session: Option<&SessionId>) -> Self {
        let attach = Attach {
            local_preferences: false,
            views: session.into_iter().map(|s| (1, s.clone(), None)).collect(),
            capabilities: Vec::new(),
        };
        Self::with_attach(rig, attach)
    }

    fn with_attach(rig: &Rig, attach: Attach) -> Self {
        Self::over(LocalSocketTransport(rig.socket()), attach)
    }

    fn over(transport: impl Transport + Clone + 'static, attach: Attach) -> Self {
        let backend = DaemonBackend::connect(&transport, "bundled".into(), attach).unwrap();
        let (tx, wake) = mpsc::channel();
        backend.add_waker(Arc::new(move || {
            tx.send(()).ok();
        }));
        backend.send(Command::WindowOpened {
            key: "main#1".into(),
            window_number: Some(1),
        });
        backend.ping().unwrap();
        Self {
            backend,
            wake,
            queue: VecDeque::new(),
        }
    }
    pub fn until(&mut self, f: impl Fn(&Event) -> bool) -> Event {
        loop {
            self.queue.extend(self.backend.drain());
            if let Some(index) = self.queue.iter().position(|e| {
                f(e) || matches!(e, Event::Failed { .. } | Event::TranscriptFailed { .. })
            }) {
                let e = self.queue.remove(index).unwrap();
                assert!(f(&e), "{e:?}");
                return e;
            }
            self.wake
                .recv_timeout(NEVER)
                .unwrap_or_else(|e| panic!("{e}: {:?}", self.queue));
        }
    }
    fn listed_parent(&mut self, session: &str, parent: Option<&str>) {
        self.until(|e| {
            let Event::Sessions(rows) = e else {
                return false;
            };
            rows.iter().any(|r| {
                r.id.as_str() == session && r.spawned_by.as_ref().map(SessionId::as_str) == parent
            })
        });
    }

    fn chat(&self, s: &SessionId, command: ChatCommand) {
        self.backend.send(Command::Chat {
            session: s.clone(),
            window: "main#1".into(),
            command,
        });
    }
    fn create(&mut self, rig: &Rig) -> SessionId {
        self.backend.send(Command::NewSession {
            cwd: rig.work(),
            ask: 1,
        });
        let Event::SessionCreated { session, .. } =
            self.until(|e| matches!(e, Event::SessionCreated { ask: 1, .. }))
        else {
            panic!()
        };
        self.chat(
            &session,
            ChatCommand::SetProvider {
                provider: Provider::Claude,
            },
        );
        session
    }
}

/// A link the test cuts: at once, or on its next connections as soon as the daemon first lists its hosts.
#[derive(Clone)]
struct Cuttable {
    socket: LocalSocketTransport,
    live: Arc<Mutex<Option<ccm_core::Waker>>>,
    short: Arc<Mutex<usize>>,
}

impl Cuttable {
    fn cut(&self, then_short: usize) {
        *self.short.lock().unwrap() = then_short;
        let close = self.live.lock().unwrap().take().unwrap();
        close();
    }
}

impl Transport for Cuttable {
    fn open(&self) -> io::Result<Connection> {
        let mut connection = self.socket.open()?;
        *self.live.lock().unwrap() = Some(connection.close.clone());
        let mut short = self.short.lock().unwrap();
        if *short > 0 {
            *short -= 1;
            connection.reader = Box::new(UntilHosts {
                daemon: connection.reader,
                frame: io::Cursor::default(),
                over: false,
            });
        }
        Ok(connection)
    }
}

/// Reads the daemon's frames up to and including its first `Event::Activity`.
struct UntilHosts {
    daemon: Box<dyn Read + Send>,
    frame: io::Cursor<Vec<u8>>,
    over: bool,
}

impl Read for UntilHosts {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.frame.position() == self.frame.get_ref().len() as u64 {
            if self.over {
                return Ok(0);
            }
            let frame: ServerFrame = framing::read(&mut self.daemon)?;
            self.over = matches!(&frame, ServerFrame::Event { event, .. } if matches!(event.0, Event::Activity(_)));
            let mut bytes = Vec::new();
            framing::write(&mut bytes, &frame)?;
            self.frame = io::Cursor::new(bytes);
        }
        self.frame.read(buf)
    }
}

#[test]
fn a_host_keeps_its_window_however_often_the_link_drops_while_reconnecting() {
    let rig = Rig::start();
    let link = Cuttable {
        socket: LocalSocketTransport(rig.socket()),
        live: Arc::default(),
        short: Arc::default(),
    };
    let mut ui = Ui::over(link.clone(), Attach::default());
    let id = ui.create(&rig);
    ui.chat(
        &id,
        ChatCommand::Send {
            prompt: PromptId("first".into()),
            text: "go".into(),
            images: vec![],
            mode: SendMode::Queue,
        },
    );
    let host = script::next(&rig.started);
    host.handshake(None);
    let homed = |e: &Event| {
        matches!(e, Event::Activity(rows)
            if rows.iter().any(|r| r.session == id && r.window.as_deref() == Some("main#1")))
    };
    ui.until(homed);
    for drops_while_reconnecting in 0..=2 {
        ui.backend.ping().unwrap();
        ui.queue.extend(ui.backend.drain());
        ui.queue.clear();
        link.cut(drops_while_reconnecting);
        for _ in 0..=drops_while_reconnecting {
            ui.until(|e| matches!(e, Event::Reattached { .. }));
        }
        ui.until(homed);
    }
    ui.backend.stop_sessions(&[id]).unwrap();
    host.await_closed();
}

#[test]
fn a_fresh_agy_turn_after_sleep_starts_on_the_desktops_clock() {
    use claude_code_manager_orch::{clock::Clock, journal::Journal};

    let mut rig = Rig::start();
    let mut ui = Ui::open(&rig, None);
    let wall = 1_797_433_461_246_i64;
    let asleep = 9_458_000;
    rig.advance(wall as u64 - asleep);
    rig.clock.advance_wall(asleep);
    let id = ui.create(&rig);
    ui.chat(
        &id,
        ChatCommand::SetProvider {
            provider: Provider::Agy,
        },
    );
    ui.chat(
        &id,
        ChatCommand::Send {
            prompt: PromptId("first".into()),
            text: "go".into(),
            images: vec![],
            mode: SendMode::Queue,
        },
    );
    let host = script::next(&rig.started);
    let native = SessionId::new("aabbccdd-0000-4000-8000-000000000002").unwrap();
    let mut wire = ccm_core::agy::Translator::new(host.spec.clone());
    let opened = serde_json::json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":native.as_str()}});
    let stamp = rig.clock.epoch_ms() as i64;
    wire.start();
    wire.on_line(r#"{"jsonrpc":"2.0","id":1,"result":{}}"#, stamp);
    for event in wire.on_line(&opened.to_string(), stamp).events {
        host.say(event);
    }
    ui.until(|e| matches!(e, Event::SessionRekeyed { to, .. } if *to == native));
    let mut watch = verbs::watch_session(&rig, native.as_str());
    for input in host.inputs() {
        for event in wire.input(input, stamp).unwrap().events {
            host.say(event);
        }
    }
    let Event::Chat(env) = ui.until(|e| {
        matches!(e, Event::Chat(env) if env.session == native &&
        matches!(&env.event, ChatEvent::Activity { activity } if activity.turn_since_ms.is_some()))
    }) else {
        panic!()
    };
    let ChatEvent::Activity { activity } = env.event else {
        panic!()
    };
    assert_eq!((activity.label, activity.since_ms), (None, None));
    assert_eq!(
        activity.turn_since_ms,
        Some(wall),
        "stamp the turn with wall time even when sleep paused daemon timers"
    );
    let Response::Watch(step) = watch.next().unwrap().unwrap() else {
        panic!()
    };
    assert_eq!(step.at_ms, wall as u64);
    rig.sync();
    let records = Journal::new(&rig.cfg.state_dir).records(native.as_str());
    assert_eq!(records.last().unwrap().at_ms, wall as u64);
    rig.advance(1_000);
    let mut mirror = Ui::open(&rig, Some(&native));
    let now = mirror.backend.welcome().server_now_ms;
    assert_eq!(now, wall + 1_000);
    let Event::Chat(env) = mirror.until(|e| {
        matches!(e, Event::Chat(env) if env.session == native &&
        matches!(&env.event, ChatEvent::Snapshot { snapshot } if snapshot.run == RunState::Running))
    }) else {
        panic!()
    };
    let ChatEvent::Snapshot { snapshot } = env.event else {
        panic!()
    };
    let a = snapshot.activity;
    assert_eq!(a.label.as_deref(), Some("requesting"));
    assert_eq!((a.since_ms, a.turn_since_ms), (Some(wall), Some(wall)));
    host.turn_ended("done");
    rig.sync();
    rig.clock.advance_wall(asleep);
    rig.sync();
    assert!(
        !host.closed(),
        "sleep must leave the idle host's monotonic TTL alone"
    );
    ui.backend.stop_sessions(&[native]).unwrap();
    mirror.backend.detach();
    ui.backend.detach();
    rig.advance(60_000);
    rig.exited();
}

#[test]
fn a_ui_turn_survives_detach_with_one_prompt_one_driver_and_one_lock() {
    const READ: i64 = 1_797_155_999_000;
    let mut rig = Rig::start();
    let mut first = Ui::open(&rig, None);
    rig.advance(READ as u64);
    let session = first.create(&rig);
    let id = session.as_str();
    let key = || "main#1".to_owned();
    first.backend.send(Command::WindowShows {
        key: key(),
        session: Some(session.clone()),
    });
    first.backend.send(Command::WindowFocused { key: key() });
    first.chat(
        &session,
        ChatCommand::SetModel {
            model: Some("sonnet".into()),
        },
    );
    let prompt = PromptId("user-id".into());
    let images = vec![ImageAttachment {
        media_type: "image/png".into(),
        base64: "YQ==".into(),
    }];
    first.chat(
        &session,
        ChatCommand::Send {
            prompt: prompt.clone(),
            images: images.clone(),
            text: "hi".into(),
            mode: SendMode::Queue,
        },
    );
    let host = script::next(&rig.started);
    host.handshake(None);
    assert_eq!(host.spec.model.as_deref(), Some("sonnet"));
    let locks = lock::sessions(&rig.cfg);
    assert_eq!(locks.holder(id).unwrap().owner, lock::OWNER);
    assert!(
        matches!(host.inputs().as_slice(),[DriverInput::Prompt{prompt:p,images:i,..}] if *p==prompt && *i==images)
    );
    assert!(
        matches!(rig.one(Request::Ls(Default::default())),Response::Listing(l) if l.sessions.len()==1 && l.sessions[0].session==id && l.sessions[0].state==State::Running && l.sessions[0].model.as_deref()==Some("sonnet"))
    );
    let mut watch = verbs::watch_session(&rig, id);
    let mut waiting = rig.open(wait(&[id]));
    first.backend.send(Command::WindowClosed { key: key() });
    first.backend.detach();
    let mut mid = Ui::open(&rig, Some(&session));
    assert_eq!(
        first.backend.welcome().machine_id,
        mid.backend.welcome().machine_id
    );
    assert_eq!(
        first.backend.welcome().daemon_epoch,
        mid.backend.welcome().daemon_epoch
    );
    mid.until(|e|matches!(e,Event::Chat(env) if env.session==session && env.host>0 && matches!(&env.event,ChatEvent::Snapshot{snapshot} if snapshot.run==RunState::Running && snapshot.prompts.iter().any(|p|p.prompt==prompt))));
    mid.until(|e| matches!(e,Event::Transcript{view:1,transcript} if transcript.session==session));
    mid.backend.detach();
    rig.advance(1000);
    verbs::claude_session_file(&rig.cfg, &rig.work(), id);
    host.turn_ended("earlier");
    assert!(
        matches!(waiting.next().unwrap().unwrap(),Response::Waited(w) if w.sessions[0].wake==Wake::Done)
    );
    assert!(matches!(watch.next().unwrap().unwrap(),Response::Watch(line) if line.session==id));
    let mut last = Ui::open(&rig, Some(&session));
    last.until(|e|matches!(e,Event::Transcript{view:1,transcript} if transcript.session==session && transcript.turns.len()==2));
    last.until(|e|matches!(e,Event::Activity(list) if list.iter().any(|a|a.session==session && a.state==SessionState::Idle)));
    let read = last.backend.viewed()[&session];
    assert_eq!(read, READ);
    last.until(|e|matches!(e,Event::Sessions(rows) if rows.iter().any(|r|r.id==session && r.last_event_ms.unwrap_or(r.mtime_ms)>read)));
    assert_eq!(host.prompts(), [("hi".to_string(), false)]);
    assert_eq!(locks.holder(id).unwrap().owner, lock::OWNER);
    assert!(matches!(
        rig.one(send(id, "more", false)),
        Response::Sent { .. }
    ));
    assert_eq!(host.prompts().len(), 2);
    assert!(rig.started.try_recv().is_err());
    assert!(matches!(
        rig.one(Request::Stop { session: id.into() }),
        Response::Stopped {
            interrupted: true,
            ..
        }
    ));
    assert!(
        host.inputs()
            .iter()
            .any(|i| matches!(i, DriverInput::Interrupt { .. }))
    );
    assert!(matches!(
        rig.one(Request::Close {
            sessions: vec![id.into()],
            all: false
        }),
        Response::Closed { .. }
    ));
    assert!(locks.holder(id).is_none());
    last.backend.detach();
    rig.advance(60_000);
    rig.exited();
}

#[test]
fn identical_window_ask_view_and_request_numbers_stay_local() {
    let rig = Rig::start();
    let mut a = Ui::open(&rig, None);
    let mut b = Ui::open(&rig, None);
    let session = a.create(&rig);
    let other = b.create(&rig);
    assert_ne!(session, other);
    for (ui, id) in [(&a, &session), (&b, &other)] {
        ui.backend.send(Command::OpenTranscript {
            view: 1,
            session: id.clone(),
            branch: None,
        });
    }
    a.chat(
        &session,
        ChatCommand::Send {
            prompt: PromptId("one".into()),
            text: "work".into(),
            images: vec![],
            mode: SendMode::Queue,
        },
    );
    let host = script::next(&rig.started);
    host.handshake(None);
    for (ui, id) in [(&mut a, &session), (&mut b, &other)] {
        let Event::Transcript { transcript, .. } =
            ui.until(|e| matches!(e, Event::Transcript { view: 1, .. }))
        else {
            panic!()
        };
        assert_eq!(transcript.session, *id);
    }
    host.say(ChatEvent::Request {
        card: RequestCard::new(
            "7",
            RequestSource::ClaudeQuestion,
            RequestBody::Questions { questions: vec![] },
            None,
        ),
    });
    let take = |ui: &mut Ui| {
        let Event::Chat(env) = ui
            .until(|e| matches!(e,Event::Chat(env) if matches!(env.event,ChatEvent::Request{..})))
        else {
            panic!()
        };
        let ChatEvent::Request { card } = env.event else {
            panic!()
        };
        card.id
    };
    let (one, two) = (take(&mut a), take(&mut b));
    assert_ne!(one, two);
    let answer = RequestAnswer::Dismiss {
        reason: None,
        interrupt: false,
    };
    b.chat(
        &session,
        ChatCommand::Answer {
            request: two,
            answer: answer.clone(),
        },
    );
    b.backend.ping().unwrap();
    assert!(
        host.inputs()
            .iter()
            .any(|i| matches!(i,DriverInput::Answer{card,answer:v} if card.id=="7" && *v==answer))
    );
    b.backend.stop_sessions(&[session]).unwrap();
    host.await_closed();
}

#[test]
fn watermark_machine_id_and_unacknowledged_prompts_survive_daemon_restart() {
    use ccm_core::persist::ReturnedStore;
    let mut rig = Rig::start();
    let mut first = Ui::open(&rig, None);
    rig.advance(42);
    let id = first.create(&rig);
    first.backend.send(Command::WindowShows {
        key: "main#1".into(),
        session: Some(id.clone()),
    });
    first.backend.send(Command::WindowFocused {
        key: "main#1".into(),
    });
    first.backend.send(Command::WindowReading {
        key: "main#1".into(),
        session: id.clone(),
        at_bottom: true,
        seen_ms: 42,
    });
    let store = ReturnedStore::new(rig.cfg.config_dir.join("returned.json"));
    store
        .keep(&id, vec![ReturnedPrompt::from("recover".to_owned())])
        .unwrap();
    let offer = |ui: &mut Ui| {
        ui.chat(&id, ChatCommand::TakeReturned);
        let Event::Chat(env) = ui
            .until(|e| matches!(e,Event::Chat(env) if matches!(env.event,ChatEvent::Returned{..})))
        else {
            panic!()
        };
        let ChatEvent::Returned {
            returned, prompts, ..
        } = env.event
        else {
            panic!()
        };
        assert_eq!(returned[0].text, "recover");
        assert_eq!(prompts.len(), 1);
        prompts
    };
    let ids = offer(&mut first);
    first.until(|e| matches!(e, Event::Sessions(_)));
    first.backend.detach();
    rig.advance(60_000);
    rig.exited();
    let (factory, started) = script::Factory::new();
    rig.started = started;
    rig.daemon = Some(
        claude_code_manager_orch::daemon::start(
            rig.cfg.clone(),
            Arc::new(rig.clock.clone()),
            Some(factory),
        )
        .unwrap(),
    );
    let mut second = Ui::open(&rig, None);
    assert_eq!(
        first.backend.welcome().machine_id,
        second.backend.welcome().machine_id
    );
    assert_ne!(
        first.backend.welcome().daemon_epoch,
        second.backend.welcome().daemon_epoch
    );
    assert_eq!(second.backend.viewed()[&id], 42);
    assert_eq!(offer(&mut second), ids);
    store
        .keep(&id, vec![ReturnedPrompt::from("newer".to_owned())])
        .unwrap();
    for _ in 0..2 {
        second.backend.ack_returned(&id, &ids);
    }
    second.backend.ping().unwrap();
    let left = store.delivery(&id).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].1.text, "newer");
    second.until(|e| matches!(e, Event::Sessions(_)));
    second.backend.detach();
    rig.advance(60_000);
    rig.exited();
}

#[test]
fn edits_broadcast_the_origin_and_attachments_keep_the_daemon_but_not_idle_hosts() {
    use ccm_domain::backend::{ComposerCommand, MetaCommand};
    let mut rig = Rig::start();
    let (session, host) = rig.spawn(Provider::Claude, None);
    host.turn_ended("done");
    let a = Ui::open(&rig, None);
    let b = Ui::open(&rig, None);
    let op = a.backend.send_with_id(Command::Meta(MetaCommand::SetNote {
        session: SessionId::new(&session).unwrap(),
        note: Some("shared".into()),
    }));
    a.backend.send(Command::Composer(ComposerCommand::SetDraft {
        key: session.clone(),
        text: "draft".into(),
        attachments: Vec::new(),
    }));
    a.backend.ping().unwrap();
    b.backend.ping().unwrap();
    let mut revisions = vec![];
    for (operation, event) in b.backend.drain_with_operations() {
        if let Some(stamp) = operation {
            assert_eq!(stamp.origin_client, a.backend.welcome().client_id);
            assert_eq!(stamp.daemon_epoch, a.backend.welcome().daemon_epoch);
            match event {
                Event::Meta { doc, .. } => {
                    assert_eq!(op, stamp.op_id);
                    assert_eq!(doc.sessions[&session].note.as_deref(), Some("shared"));
                }
                Event::Composer { doc, .. } => assert_eq!(doc.drafts[&session].text, "draft"),
                _ => panic!("unexpected broadcast"),
            }
            revisions.push(stamp.rev);
        }
    }
    assert_eq!(revisions, [1, 2]);
    rig.advance(1_800_000);
    host.await_closed();
    rig.advance(61_000);
    b.backend.ping().unwrap();
    a.backend.detach();
    b.backend.detach();
    rig.advance(60_000);
    rig.exited();
}

#[test]
fn rekey_moves_meta_and_read_state_once_and_keeps_a_ui_steer_on_the_original_host() {
    use ccm_core::driver::Placement;
    use ccm_domain::backend::MetaCommand;
    let mut rig = Rig::start();
    let mut ui = Ui::open(&rig, None);
    let mut mirror = Ui::open(&rig, None);
    let id = ui.create(&rig);
    let native = SessionId::new("aabbccdd-0000-4000-8000-000000000001").unwrap();
    ui.chat(
        &id,
        ChatCommand::SetProvider {
            provider: Provider::Agy,
        },
    );
    ui.backend.send(Command::Meta(MetaCommand::SetAlias {
        session: id.clone(),
        alias: Some("kept".into()),
    }));
    let send = |text: &str, mode| ChatCommand::Send {
        prompt: PromptId(text.into()),
        text: text.into(),
        images: vec![],
        mode,
    };
    ui.chat(&id, send("go", SendMode::Queue));
    let host = script::next(&rig.started);
    host.handshake(Some(native.as_str()));
    for client in [&mut ui, &mut mirror] {
        client.until(
            |event| matches!(event,Event::SessionRekeyed{from,to} if *from==id && *to==native),
        );
        client.until(|event|matches!(event,Event::Meta{rev:2,doc} if !doc.sessions.contains_key(id.as_str()) && doc.sessions.get(native.as_str()).and_then(|s|s.alias.as_deref())==Some("kept")));
        client.backend.ping().unwrap();
        let viewed = client.backend.viewed();
        assert!(viewed.contains_key(&native) && !viewed.contains_key(&id));
    }
    mirror.chat(&native, send("steer", SendMode::Steer));
    mirror.backend.ping().unwrap();
    assert!(host.inputs().iter().any(
        |i| matches!(i,DriverInput::Prompt{prompt,place:Placement::Steer,..} if prompt.0=="steer")
    ));
    assert!(rig.started.try_recv().is_err());
    assert!(
        matches!(rig.one(Request::Ls(Default::default())),Response::Listing(l) if l.sessions.len()==1 && l.sessions[0].session==native.as_str())
    );
    ui.backend.stop_sessions(&[native]).unwrap();
    mirror.backend.detach();
    ui.backend.detach();
    rig.advance(60_000);
    rig.exited();
}

#[test]
fn large_commands_and_replies_span_frames_without_losing_the_attachment() {
    use ccm_core::transport::framing::MAX_FRAME;
    use ccm_domain::backend::MetaCommand;
    let rig = Rig::start();
    let mut ui = Ui::open(&rig, None);
    let session = ui.create(&rig);
    let note = "x".repeat(MAX_FRAME + 1);
    ui.backend.send(Command::Meta(MetaCommand::SetNote {
        session: session.clone(),
        note: Some(note.clone()),
    }));
    ui.until(|e|matches!(e,Event::Meta{doc,..} if doc.sessions.get(session.as_str()).and_then(|s|s.note.as_ref())==Some(&note)));
    ui.backend.ping().unwrap();
}

#[test]
fn refusing_an_over_budget_operation_keeps_the_client_live() {
    let rig = Rig::start();
    let mut ui = Ui::open(&rig, None);
    ui.backend.send(Command::ReadImage {
        path: "x".repeat(ccm_core::transport::framing::MAX_MESSAGE),
    });
    ui.until(|e| matches!(e,Event::Failed{error,..} if error.contains("transfer limit")));
    ui.backend.ping().unwrap();
    ui.create(&rig);
}

#[test]
fn deleting_an_idle_host_excludes_both_ui_and_cli_sends_until_exit() {
    let rig = Rig::start();
    let (id, host) = rig.spawn(Provider::Claude, None);
    verbs::claude_session_file(&rig.cfg, &rig.work(), &id);
    host.turn_ended("done");
    rig.sync();
    let s = SessionId::new(&id).unwrap();
    let mut ui = Ui::open(&rig, None);
    ui.until(|e| matches!(e,Event::Sessions(rows) if rows.iter().any(|r|r.id==s)));
    let release = host.hold_exit();
    ui.backend.send(Command::Delete {
        sessions: vec![s.clone()],
    });
    ui.backend.ping().unwrap();
    assert!(
        matches!(rig.one(send(&id,"CLI",false)),Response::Error{message,..} if message==ccm_core::hosts::DELETING)
    );
    ui.chat(
        &s,
        ChatCommand::Send {
            prompt: PromptId("blocked".into()),
            text: "UI".into(),
            images: vec![],
            mode: SendMode::Queue,
        },
    );
    ui.until(|e| matches!(e,Event::Failed{error,..} if error==ccm_core::hosts::DELETING));
    assert!(rig.started.try_recv().is_err());
    assert_eq!(host.prompts().len(), 1);
    release.send(()).unwrap();
    ui.until(|e| matches!(e,Event::Deleted{sessions,..} if sessions.contains(&s)));
}

#[test]
fn a_delete_answers_after_its_hosts_exit_and_other_commands_are_answered_meanwhile() {
    let rig = Rig::start();
    let (id, host) = rig.spawn(Provider::Claude, None);
    verbs::claude_session_file(&rig.cfg, &rig.work(), &id);
    host.turn_ended("done");
    rig.sync();
    let s = SessionId::new(&id).unwrap();
    let mut ui = Ui::open(&rig, None);
    ui.until(|e| matches!(e,Event::Sessions(rows) if rows.iter().any(|r|r.id==s)));
    let release = host.hold_exit();
    ui.backend.send(Command::Delete {
        sessions: vec![s.clone()],
    });
    ui.backend.send(Command::LoadSettings);
    ui.until(|e| matches!(e, Event::Settings(_)));
    release.send(()).unwrap();
    let mut seen = Vec::new();
    while !seen.iter().any(|e| matches!(e, Event::Deleted { .. })) {
        seen.extend(ui.queue.drain(..));
        seen.extend(ui.backend.drain());
        if !seen.iter().any(|e| matches!(e, Event::Deleted { .. })) {
            ui.wake
                .recv_timeout(NEVER)
                .unwrap_or_else(|e| panic!("{e}: {seen:?}"));
        }
    }
    let at = |hit: &dyn Fn(&Event) -> bool| seen.iter().position(hit);
    let exit = at(
        &|e| matches!(e, Event::Chat(env) if env.session == s && matches!(&env.event, ChatEvent::Exit { exit } if exit.closed)),
    );
    let deleted = at(&|e| matches!(e, Event::Deleted { sessions, .. } if sessions.contains(&s)));
    assert!(
        exit.is_some_and(|exit| Some(exit) < deleted),
        "the host's exit reaches the UI before its delete: exit {exit:?}, deleted {deleted:?}"
    );
}

#[test]
fn retrying_a_failed_first_launch_changes_provider_in_the_driver_machine_and_journal() {
    use claude_code_manager_orch::{journal::Journal, protocol::SendAction};
    let rig = Rig::start();
    let mut ui = Ui::open(&rig, None);
    let id = ui.create(&rig);
    let held = lock::sessions(&rig.cfg).acquire(id.as_str()).unwrap();
    let prompt = |text: &str| ChatCommand::Send {
        prompt: PromptId(text.into()),
        text: text.into(),
        images: Vec::new(),
        mode: SendMode::Queue,
    };
    ui.chat(&id, prompt("first"));
    ui.until(|e|matches!(e,Event::Chat(c) if matches!(&c.event,ChatEvent::Exit{exit} if exit.spawn_failed)));
    drop(held);
    ui.chat(
        &id,
        ChatCommand::SetProvider {
            provider: Provider::Codex,
        },
    );
    ui.chat(&id, prompt("retry"));
    let driver = script::next(&rig.started);
    assert_eq!(driver.provider, Provider::Codex);
    assert!(
        driver
            .spec
            .env
            .contains(&("CCM_SESSION_ID".into(), id.to_string()))
    );
    driver.handshake(None);
    rig.sync();
    assert!(
        matches!(rig.one(Request::Ls(Default::default())),Response::Listing(l) if l.sessions[0].provider==Provider::Codex)
    );
    assert!(matches!(
        rig.one(send(id.as_str(), "next", true)),
        Response::Sent {
            action: SendAction::Steered,
            ..
        }
    ));
    driver.turn_ended("done");
    assert!(
        matches!(rig.one(wait(&[id.as_str()])),Response::Waited(w) if w.sessions[0].provider==Provider::Codex)
    );
    let recovered = Journal::new(&rig.cfg.state_dir).load();
    assert_eq!(recovered[0].provider, Provider::Codex);
    ui.backend.stop_sessions(&[id]).unwrap();
}

#[test]
fn stop_sessions_ignores_vanished_ids_but_waits_for_a_removed_spawns_exit() {
    let rig = Rig::start();
    let (id, live) = rig.spawn(Provider::Claude, None);
    let mut pending = rig.open(Request::Spawn {
        automation: None,
        provider: Provider::Claude,
        cwd: rig.work(),
        prompt: "stall".into(),
        model: None,
        effort: None,
        parent: None,
    });
    let stalled = script::next(&rig.started);
    let release = stalled.hold_exit();
    let ui = Ui::open(&rig, None);
    let gone = SessionId::new("already-gone").unwrap();
    let closing = stalled.spec.session.clone();
    rig.advance(rig.cfg.timers.handshake_ms);
    assert!(matches!(pending.next(), Some(Ok(Response::Error { .. }))));
    assert!(
        matches!(rig.one(Request::Ls(Default::default())),Response::Listing(l) if l.sessions.len()==1)
    );
    assert!(matches!(
        rig.one(Request::Close {
            sessions: vec![gone.to_string()],
            all: false
        }),
        Response::Error { .. }
    ));
    let (done, completion) = mpsc::channel();
    std::thread::scope(|scope| {
        let backend = &ui.backend;
        scope.spawn(move || {
            done.send(backend.stop_sessions(&[closing, gone, SessionId::new(id).unwrap()]))
                .unwrap();
        });
        live.await_closed();
        ui.backend.ping().unwrap();
        assert!(
            completion.try_recv().is_err(),
            "a forgotten handshake is still closing"
        );
        release.send(()).unwrap();
        completion.recv_timeout(NEVER).unwrap().unwrap();
    });
    stalled.await_closed();
    assert!(
        lock::sessions(&rig.cfg)
            .holder(stalled.spec.session.as_str())
            .is_none()
    );
    ui.backend
        .stop_sessions(std::slice::from_ref(&stalled.spec.session))
        .unwrap();
}

#[test]
fn withdrawal_returns_to_the_sender_even_when_another_client_drives_the_session() {
    let rig = Rig::start();
    let mut first = Ui::open(&rig, None);
    let second = Ui::open(&rig, None);
    let id = first.create(&rig);
    let send = |text: &str| ChatCommand::Send {
        prompt: PromptId(text.into()),
        text: text.into(),
        images: vec![],
        mode: SendMode::Queue,
    };
    first.chat(&id, send("running"));
    let host = script::next(&rig.started);
    host.handshake(None);
    first.chat(&id, send("first"));
    first.backend.ping().unwrap();
    second.chat(&id, send("second"));
    second.chat(
        &id,
        ChatCommand::Withdraw {
            prompt: PromptId("first".into()),
        },
    );
    second.backend.ping().unwrap();
    first.until(|e|matches!(e,Event::Chat(env) if matches!(&env.event,ChatEvent::Returned{prompts,..} if prompts==&[PromptId("first".into())])));
    assert!(
        !second
            .backend
            .drain()
            .iter()
            .any(|e| matches!(e,Event::Chat(env) if matches!(&env.event,ChatEvent::Returned{..})))
    );
}

#[test]
fn queued_peer_broadcasts_cannot_consume_a_local_edit_with_the_same_operation_number() {
    use ccm_domain::backend::{ComposerCommand, MetaCommand};
    let rig = Rig::start();
    let a = Ui::open(&rig, None);
    let b = Ui::open(&rig, None);
    let edit = |ui: &Ui, value: &str| {
        ui.backend.send(Command::Meta(MetaCommand::SetNote {
            session: SessionId::new("one").unwrap(),
            note: Some(value.into()),
        }));
        ui.backend
            .send(Command::Composer(ComposerCommand::SetDraft {
                key: "one".into(),
                text: value.into(),
                attachments: Vec::new(),
            }));
        let mut sessions = ccm_domain::backend::settings::SessionSettings::default();
        sessions.codex.binary_path = value.into();
        ui.backend.send(Command::SaveSessions(sessions));
        ui.backend.ping().unwrap();
    };
    edit(&a, "peer");
    edit(&b, "mine");
    let mut documents = 0;
    for (op, e) in b.backend.drain_with_operations() {
        match e {
            Event::Meta { doc, .. } => {
                assert_eq!(doc.sessions["one"].note.as_deref(), Some("mine"))
            }
            Event::Composer { doc, .. } => assert_eq!(doc.drafts["one"].text, "mine"),
            Event::Settings(config) => assert_eq!(config.sessions.codex.binary_path, "mine"),
            _ => continue,
        }
        assert_eq!(op.unwrap().origin_client, b.backend.welcome().client_id);
        documents += 1;
    }
    assert_eq!(documents, 3);
}

#[test]
fn a_peer_that_stops_reading_cannot_hold_other_peers_or_the_daemon_open() {
    use ccm_core::transport::framing;
    use ccm_domain::backend::wire::{ClientFrame, Hello, PROTOCOL, ServerFrame, WireCommand};
    use std::{io::Write, os::unix::net::UnixStream};
    let mut rig = Rig::start();
    let mut stalled = UnixStream::connect(rig.socket()).unwrap();
    stalled.set_write_timeout(Some(NEVER)).unwrap();
    stalled.set_read_timeout(Some(NEVER)).unwrap();
    stalled.write_all(framing::PREFACE).unwrap();
    framing::write(
        &mut stalled,
        &ClientFrame::Hello(Hello {
            build_id: "test".into(),
            protocol_min: PROTOCOL,
            protocol_max: PROTOCOL,
        }),
    )
    .unwrap();
    assert!(matches!(
        framing::read(&mut stalled).unwrap(),
        ServerFrame::Welcome(_)
    ));
    framing::write(&mut stalled, &ClientFrame::Attach(Attach::default())).unwrap();
    let mut other = Ui::open(&rig, None);
    let flood = std::thread::spawn(move || {
        let path = "x".repeat(32 * 1024);
        for op_id in 1..=1024 {
            let frame = ClientFrame::Command {
                op_id,
                command: Box::new(WireCommand(Command::ReadImage { path: path.clone() })),
            };
            if framing::write(&mut stalled, &frame).is_err() {
                return true;
            }
        }
        false
    });
    other.create(&rig);
    other.backend.ping().unwrap();
    assert!(flood.join().unwrap(), "disconnect the over-budget reader");
    other.backend.detach();
    rig.advance(60_000);
    rig.exited();
}

/// A desktop from before `USAGE`: its `Attach` declares nothing beyond the protocol.
fn older_desktop(rig: &Rig) -> std::os::unix::net::UnixStream {
    use std::io::Write;
    let mut s = std::os::unix::net::UnixStream::connect(rig.socket()).unwrap();
    s.set_read_timeout(Some(NEVER)).unwrap();
    s.write_all(framing::PREFACE).unwrap();
    let hello = Hello {
        protocol_min: PROTOCOL,
        protocol_max: PROTOCOL,
        build_id: "older".into(),
    };
    framing::write(&mut s, &ClientFrame::Hello(hello)).unwrap();
    let ServerFrame::Welcome(welcome) = framing::read(&mut s).unwrap() else {
        panic!("no Welcome")
    };
    assert_eq!(PROJECTS, "projects_v3");
    let older = ["projects", "projects_v2"];
    assert!(!welcome.capabilities.iter().any(|c| older.contains(&c.as_str())));
    for offered in [USAGE, PROJECTS, DRAFT_ATTACHMENTS] {
        assert!(
            welcome.capabilities.iter().any(|c| c == offered),
            "the daemon offers {offered}"
        );
    }
    let attach = Attach {
        local_preferences: true,
        ..Attach::default()
    };
    framing::write(&mut s, &ClientFrame::Attach(attach)).unwrap();
    s
}

#[test]
fn usage_and_projects_reach_only_a_desktop_that_declared_them() {
    use claude_code_manager_core::registry::{RegistryStore, testkit};
    let rig = Rig::start();
    let mut older = older_desktop(&rig);
    let mut ui = Ui::open(&rig, None);
    ui.backend.send(Command::RefreshUsage {
        provider: Some(Provider::Claude),
    });
    ui.until(|e| {
        matches!(
            e,
            Event::Usage {
                update: UsageUpdate::Fetched { .. },
                ..
            }
        )
    });
    let attach = Attach {
        local_preferences: true,
        ..Attach::default()
    };
    let socket = LocalSocketTransport(rig.socket());
    ui.backend = DaemonBackend::connect(&socket, "bundled".into(), attach).unwrap();
    let (tx, wake) = mpsc::channel();
    ui.backend.add_waker(Arc::new(move || {
        tx.send(()).ok();
    }));
    ui.wake = wake;
    ui.until(|e| matches!(e, Event::Projects(doc) if doc.spaces.is_empty()));
    testkit::space(
        &RegistryStore::new(&rig.cfg.config_dir),
        "dev",
        rig.dir.path(),
    )
    .unwrap();
    ui.backend.send(Command::Projects(
        ccm_domain::backend::ProjectsCommand::Load,
    ));
    ui.until(|e| matches!(e, Event::Projects(doc) if doc.spaces.len() == 1));
    // Everything the daemon sent the older desktop before its barrier's answer is in by then.
    framing::write(&mut older, &ClientFrame::Barrier { op_id: 7 }).unwrap();
    loop {
        match framing::read::<ServerFrame>(&mut older).unwrap() {
            ServerFrame::Ack { op_id: 7 } => break,
            ServerFrame::Event { event, .. } => assert!(
                !matches!(event.0, Event::Usage { .. } | Event::Projects(_)),
                "an older desktop heard {:?}",
                event.0
            ),
            _ => {}
        }
    }
}

#[test]
fn a_desktop_that_cannot_say_where_it_is_scrolled_reads_by_focus() {
    let rig = Rig::start();
    let mut ui = Ui::open(&rig, None);
    let id = "33333333-3333-4333-8333-333333333333";
    verbs::claude_session_file(&rig.cfg, &rig.work(), id);
    let session = SessionId::new(id).unwrap();
    ui.backend.send(Command::LoadSessions);
    let Event::Sessions(rows) =
        ui.until(|e| matches!(e, Event::Sessions(rows) if rows.iter().any(|r| r.id == session)))
    else {
        panic!()
    };
    let last = rows
        .iter()
        .find(|r| r.id == session)
        .and_then(|r| r.last_event_ms);
    let key = || "main#1".to_owned();
    let looks_at_it = [
        Command::WindowOpened {
            key: key(),
            window_number: None,
        },
        Command::WindowShows {
            key: key(),
            session: Some(session.clone()),
        },
        Command::WindowFocused { key: key() },
    ];
    for command in &looks_at_it[1..] {
        ui.backend.send(command.clone());
    }
    ui.backend.ping().unwrap();
    assert_eq!(ui.backend.viewed().get(&session), None);
    let mut older = older_desktop(&rig);
    for (op_id, command) in (1..).zip(looks_at_it) {
        let command = Box::new(WireCommand(command));
        framing::write(&mut older, &ClientFrame::Command { op_id, command }).unwrap();
    }
    let read = || ui.backend.viewed().get(&session).copied();
    assert!(ccm_core::timing::poll_until(NEVER, || read() == last && last.is_some()));
}

#[test]
fn an_attached_peer_receives_spawn_ancestry_on_rekey_and_continuous_wait_times() {
    let mut rig = Rig::start();
    let native = "aabbccdd-0000-4000-8000-000000000024";
    verbs::claude_session_file(&rig.cfg, &rig.work(), native);
    let mut ui = Ui::open(&rig, None);
    ui.listed_parent(native, None);
    let mut pending = rig.open(Request::Spawn {
        automation: None,
        provider: Provider::Agy,
        cwd: rig.work(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: Some("root".into()),
    });
    let worker = script::next(&rig.started);
    worker.handshake(Some(native));
    assert!(matches!(pending.next(), Some(Ok(Response::Spawned { .. }))));
    ui.listed_parent(native, Some("root"));

    let wait_for = |ui: &mut Ui, state, since| {
        ui.until(|e| {
            let Event::Activity(hosts) = e else {
                return false;
            };
            hosts.iter().any(|h| {
                h.session.as_str() == native && h.state == state && h.waiting_since_ms == since
            })
        });
    };
    wait_for(&mut ui, SessionState::Running, None);
    rig.clock.advance_wall(500);
    worker.say(ChatEvent::Run {
        run: RunState::RequiresAction,
    });
    wait_for(&mut ui, SessionState::AwaitingInput, Some(500));
    rig.clock.advance_wall(700);
    worker.say(ChatEvent::Run {
        run: RunState::RequiresAction,
    });
    rig.sync();
    let mut peer = Ui::open(&rig, None);
    wait_for(&mut peer, SessionState::AwaitingInput, Some(500));
    worker.say(ChatEvent::Run {
        run: RunState::Running,
    });
    wait_for(&mut ui, SessionState::Running, None);
    worker.say(ChatEvent::Run {
        run: RunState::RequiresAction,
    });
    wait_for(&mut ui, SessionState::AwaitingInput, Some(1200));
    worker.turn_ended("done");
    peer.backend.detach();
    ui.backend
        .stop_sessions(&[SessionId::new(native).unwrap()])
        .unwrap();
    ui.backend.detach();
    rig.advance(rig.cfg.timers.daemon_idle_ms);
    rig.exited();
}

pub(super) fn check_listed_parent(rig: &Rig, session: &str, parent: &str) {
    let mut ui = Ui::open(rig, None);
    ui.listed_parent(session, Some(parent));
    ui.backend.detach();
}

#[test]
fn a_worker_that_does_not_exit_in_time_keeps_its_owner_out_of_the_trash() {
    let rig = Rig::start();
    let (id, host) = rig.spawn(Provider::Claude, None);
    let worker = SessionId::new(id).unwrap();
    let owner = SessionId::new("aaaabbbb-0000-4000-8000-000000000111").unwrap();
    for session in [&owner, &worker] {
        verbs::claude_session_file(&rig.cfg, &rig.work(), session.as_str());
    }
    ccm_core::persist::ParentsStore::new(rig.cfg.config_dir.join("spawn-parents.json"))
        .record(worker.as_str(), owner.as_str())
        .unwrap();
    host.turn_ended("done");
    rig.sync();
    let mut ui = Ui::open(&rig, None);
    ui.listed_parent(worker.as_str(), Some(owner.as_str()));
    let release = host.hold_exit();
    let family = vec![owner.clone(), worker.clone()];
    ui.backend.send(Command::Delete {
        sessions: family.clone(),
    });
    let Event::Deleted {
        sessions, refused, ..
    } = ui.until(|e| matches!(e, Event::Deleted { .. }))
    else {
        panic!()
    };
    release.send(()).unwrap();
    host.await_closed();
    assert!(sessions.is_empty());
    assert_eq!(refused.len(), 2);
    assert!(refused.contains(&(worker, "its CLI did not exit in time".into())));
    assert!(refused.iter().any(|(id, _)| id == &owner));
    ui.backend.send(Command::Delete {
        sessions: family.clone(),
    });
    let Event::Deleted {
        sessions, refused, ..
    } = ui.until(|e| matches!(e, Event::Deleted { .. }))
    else {
        panic!()
    };
    assert!(refused.is_empty(), "{refused:?}");
    assert_eq!(sessions, family);
}
