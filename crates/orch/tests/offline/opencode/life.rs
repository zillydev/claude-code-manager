//! A session through every verb, hosted by a real shim on a service that plays what the real one said when it was asked
//! for the same.

use std::path::Path;
use std::sync::Arc;

use ccm_core::timing::poll_until;
use ccm_domain::Provider;
use claude_code_manager_core::session::reader::address;
use claude_code_manager_core::store::opencode::testkit::model::Say;
use claude_code_manager_core::store::opencode::testkit::{FakeService, trace};
use claude_code_manager_orch::clock::SystemClock;
use claude_code_manager_orch::protocol::{
    AnswerSpec, LsSpec, Request, Response, Row, SendAction, State, WaitReport, code,
};
use claude_code_manager_orch::{OrchConfig, client, daemon};
use serde_json::json;

use crate::automation::exe;
use crate::{NEVER, send, wait};

/// A daemon on the home in `root`, whose OpenCode sessions ask before they run a command.
pub struct Life {
    cfg: OrchConfig,
    work: String,
    daemon: Option<daemon::Handle>,
}

impl Drop for Life {
    fn drop(&mut self) {
        if let Some(daemon) = self.daemon.take() {
            daemon.shutdown().unwrap();
        }
    }
}

impl Life {
    pub fn start(root: &Path) -> Life {
        let mut cfg = OrchConfig::in_dir(root);
        cfg.shim_exe = Some(exe());
        cfg.path = Some(format!("{}:/usr/bin:/bin", root.join("bin").display()));
        // A folder the service knew before the recording began is a playing's `<home>/work`.
        for folder in ["opencode/work", "bin", "home", "config"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        // The service runs: nothing here may start one.
        std::os::unix::fs::symlink("/usr/bin/false", root.join("bin/opencode")).unwrap();
        let settings = json!({ "sessions": { "opencode": { "autoApprove": false } } });
        std::fs::write(cfg.config_dir.join("config.json"), settings.to_string()).unwrap();
        let daemon = daemon::start(cfg.clone(), Arc::new(SystemClock::new()), None).unwrap();
        Life {
            cfg,
            work: root.join("opencode/work").display().to_string(),
            daemon: Some(daemon),
        }
    }

    fn one(&self, request: Request) -> Response {
        let mut answers = client::request(&self.cfg, &request, None)
            .unwrap()
            .deadline(NEVER);
        answers.next().unwrap().unwrap()
    }

    fn wait(&self, session: &str) -> WaitReport {
        match self.one(wait(&[session])) {
            Response::Waited(report) => report,
            other => panic!("{other:?}"),
        }
    }

    fn done(&self, session: &str) {
        let report = self.wait(session);
        assert_eq!(report.code, code::DONE, "{report:?}");
    }

    fn send(&self, session: &str, prompt: String, now: bool) -> SendAction {
        match self.one(send(session, &prompt, now)) {
            Response::Sent { action, .. } => action,
            other => panic!("{other:?}"),
        }
    }

    fn row(&self) -> Row {
        match self.one(Request::Ls(LsSpec::default())) {
            Response::Listing(mut list) => list.sessions.remove(0),
            other => panic!("{other:?}"),
        }
    }

    fn close(&self) {
        let all = Request::Close {
            sessions: Vec::new(),
            all: true,
        };
        assert!(matches!(self.one(all), Response::Closed { .. }));
    }

    /// Its reply is under way, where the next verb is to find it.
    fn replies(&self) -> Row {
        let mut row = self.row();
        assert!(
            poll_until(NEVER, || {
                row = self.row();
                row.step.as_deref() == Some("responding")
            }),
            "{row:?}"
        );
        row
    }

    /// Every verb in turn; gives the session. `script` ends a prompt in what the model is to do, where there is one.
    pub fn walk(&self, script: fn(&[&[Say]]) -> String) -> String {
        let shell = json!({ "command": "echo one", "description": "Say one" });
        let first = script(&[&[Say::call("shell", shell)], &[Say::text("It ran. ")]]);
        let spawned = self.one(Request::Spawn {
            automation: None,
            provider: Provider::OpenCode,
            cwd: self.work.clone(),
            prompt: format!("Say one in the shell{first}"),
            model: None,
            effort: None,
            parent: None,
        });
        let Response::Spawned { session: id, .. } = spawned else {
            panic!("{spawned:?}")
        };
        assert!(id.starts_with("ses_"), "{id}");

        let asked = self.wait(&id);
        let card = asked.sessions[0].card.clone().unwrap();
        assert_eq!(
            (asked.code, card.text.as_str()),
            (code::INPUT, "shell: echo one")
        );
        let answered = self.one(Request::Answer {
            session: id.clone(),
            request: card.request,
            answer: AnswerSpec::Allow,
        });
        assert!(
            matches!(answered, Response::Answered { .. }),
            "{answered:?}"
        );
        self.done(&id);

        let count = script(&[
            &[Say::Slow {
                parts: 8,
                gap_ms: 50,
            }],
            &[Say::text("Said so. ")],
        ]);
        assert_eq!(
            self.send(&id, format!("Count to eight{count}"), false),
            SendAction::Started
        );
        self.replies();
        let after = script(&[&[Say::text("Then this. ")]]);
        assert_eq!(
            self.send(&id, format!("Then this{after}"), false),
            SendAction::Queued
        );
        assert_eq!(
            self.send(&id, "Say so when you are there".into(), true),
            SendAction::Steered
        );
        self.done(&id);

        let long = script(&[&[Say::Slow {
            parts: 400,
            gap_ms: 50,
        }]]);
        assert_eq!(
            self.send(&id, format!("Count on{long}"), false),
            SendAction::Started
        );
        let row = self.replies();
        assert_eq!(
            (row.state, row.rss_bytes),
            (State::Running, None),
            "the service is the user's"
        );
        assert_eq!(
            (row.model.as_deref(), row.effort.as_deref()),
            (Some("stub/m"), Some("default"))
        );
        let stopped = self.one(Request::Stop {
            session: id.clone(),
        });
        assert!(
            matches!(
                stopped,
                Response::Stopped {
                    interrupted: true,
                    ..
                }
            ),
            "{stopped:?}"
        );
        self.done(&id);

        self.close();
        assert_eq!(self.row().state, State::Cold);
        let again = script(&[&[Say::text("Here again. ")]]);
        assert_eq!(
            self.send(&id, format!("Go on{again}"), false),
            SendAction::Resumed
        );
        self.done(&id);
        self.close();
        id
    }

    /// What `ccm session read` shows of it, a line for each prompt and reply.
    pub fn said(&self, session: &str) -> Vec<String> {
        let doc = address::open(&daemon::disk::roots(&self.cfg), session)
            .unwrap()
            .doc;
        doc.turns
            .iter()
            .map(|turn| turn.prose().trim().to_owned())
            .collect()
    }
}

#[test]
fn a_session_goes_through_every_verb_and_is_resumed_cold() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let service = FakeService::play(&trace("verbs"), &root.join("opencode")).unwrap();
    let life = Life::start(&root);
    let id = life.walk(|_| String::new());
    assert_eq!(service.verdict(), Ok(()));
    let counted = "part0 part1 part2 part3 part4 part5 part6 part7";
    let said = life.said(&id);
    let (whole, stopped) = said.split_at(9);
    assert_eq!(
        whole,
        [
            "Say one in the shell",
            "It ran.",
            "Count to eight",
            counted,
            "Say so when you are there",
            "Said so.",
            "Then this",
            "Then this.",
            "Count on"
        ]
    );
    assert!(stopped[0].starts_with("part0"), "{stopped:?}");
    assert_eq!(stopped[1..], ["[stopped]", "Go on", "Here again."]);
}
