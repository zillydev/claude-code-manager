//! The app and the daemon over one lock folder: a session live in the daemon is refused in the app's `Hosts`, one live
//! in the app refuses the daemon's `send`, and closing on either side hands the session to the other.

use std::sync::{Arc, mpsc};

use ccm_core::hosts::{HostStores, Hosts, Launch};
use ccm_core::persist::ReturnedStore;
use ccm_core::session_lock::LockDir;
use ccm_domain::backend::chat::{ChatCommand, ChatEvent, PromptId, SendMode};
use ccm_domain::session::{Provider, SessionId};
use ccm_domain::{Command, Event};
use claude_code_manager_orch::protocol::{Request, Response, SendAction};

use crate::script::{Factory, next};
use crate::{NEVER, Rig, send};

const WINDOW: &str = "main#1";

/// The app's host manager, locking as the app does in the daemon's lock folder.
struct App {
    hosts: Hosts,
    events: mpsc::Receiver<Vec<Event>>,
    started: mpsc::Receiver<crate::script::Scripted>,
}

impl App {
    fn new(rig: &Rig) -> App {
        let (factory, started) = Factory::new();
        let (tx, events) = mpsc::channel();
        let locks = LockDir {
            dir: rig.cfg.config_dir.join("locks"),
            owner: "Claude Code Manager".into(),
        };
        let launch = Launch {
            claude_root: rig.dir.path().join("claude"),
            locks: Some(locks),
            ..Launch::default()
        };
        let stores = HostStores::returning(Arc::new(ReturnedStore::new(
            rig.dir.path().join("app-returned.json"),
        )));
        let hosts = Hosts::new(
            factory,
            launch,
            Arc::new(move |batch| drop(tx.send(batch))),
            stores,
        );
        hosts.handle(Command::WindowOpened {
            key: WINDOW.into(),
            window_number: None,
        });
        App {
            hosts,
            events,
            started,
        }
    }

    fn send(&self, session: &str, cwd: &str) {
        let id = SessionId::new(session).unwrap();
        self.hosts.know(id.clone(), Provider::Claude, cwd.into());
        let prompt = PromptId(format!("p-{session}"));
        self.hosts.handle(Command::Chat {
            session: id,
            window: WINDOW.into(),
            command: ChatCommand::Send {
                prompt,
                text: "from the app".into(),
                images: Vec::new(),
                mode: SendMode::Queue,
            },
        });
    }

    /// The next `Exit` the app's hosts report.
    fn exit(&self) -> ccm_domain::backend::chat::HostExit {
        loop {
            let batch = self.events.recv_timeout(NEVER).unwrap();
            for event in batch {
                if let Event::Chat(envelope) = event
                    && let ChatEvent::Exit { exit } = envelope.event
                {
                    return exit;
                }
            }
        }
    }
}

#[test]
fn the_app_and_the_daemon_never_run_two_clis_on_one_session() {
    let rig = Rig::start();
    let app = App::new(&rig);
    let (s, daemon_host) = rig.spawn(Provider::Claude, None);

    app.send(&s, &rig.work());
    let refused = app.exit();
    assert!(refused.spawn_failed, "{refused:?}");
    assert!(
        refused
            .stderr_tail
            .iter()
            .any(|l| l.contains("already live in the ccm session daemon")),
        "{refused:?}"
    );
    assert!(app.started.try_recv().is_err(), "no second CLI started");

    daemon_host.turn_ended("done");
    assert!(matches!(
        rig.one(Request::Close {
            sessions: vec![s.clone()],
            all: false
        }),
        Response::Closed { .. }
    ));
    app.send(&s, &rig.work());
    let in_app = next(&app.started);
    assert_eq!(
        in_app.prompts(),
        [("from the app".to_string(), false)],
        "the handoff to the app starts once the daemon let go"
    );

    let refusal = rig.one(send(&s, "from the daemon", false));
    assert!(
        matches!(&refusal, Response::Error { message, .. } if message.contains("live in Claude Code Manager")),
        "{refusal:?}"
    );
    assert!(
        rig.started.try_recv().is_err(),
        "the daemon started nothing"
    );

    app.hosts.handle(Command::Chat {
        session: SessionId::new(&s).unwrap(),
        window: WINDOW.into(),
        command: ChatCommand::Close { force: true },
    });
    app.exit();
    assert_eq!(
        rig.one(send(&s, "now mine", false)),
        Response::Sent {
            session: s.clone(),
            action: SendAction::Resumed
        }
    );
    assert_eq!(
        next(&rig.started).prompts(),
        [("now mine".to_string(), false)],
        "and back to the daemon once the app closed it"
    );
}
