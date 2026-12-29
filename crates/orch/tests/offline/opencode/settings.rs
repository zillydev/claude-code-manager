//! What a session is asked to run on across starts, some of which OpenCode refuses over it.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{Applied, ChatEvent, HostExit};
use claude_code_manager_core::store::opencode::testkit::Store;
use claude_code_manager_orch::protocol::{LsSpec, Request, Response, code};

use super::NATIVE;
use crate::script::{self, Scripted};
use crate::{Rig, wait};

fn on(rig: &Rig) -> (Option<String>, Option<String>) {
    let Response::Listing(mut list) = rig.one(Request::Ls(LsSpec::default())) else {
        panic!("no listing")
    };
    let row = list.sessions.remove(0);
    (row.model, row.effort)
}

/// Sent to the cold session: the host that starts for it.
fn send(rig: &Rig, model: Option<&str>) -> Scripted {
    let sent = rig.one(Request::Send {
        session: NATIVE.into(),
        prompt: "go on".into(),
        now: false,
        model: model.map(Into::into),
        effort: None,
    });
    assert!(matches!(sent, Response::Sent { .. }), "{sent:?}");
    script::next(&rig.started)
}

#[test]
fn a_start_refused_over_a_model_asks_nothing_of_the_next() {
    let rig = Rig::start();
    let store = Store::at(&rig.dir.path().join("opencode"));
    store.begin(NATIVE, &rig.work(), 1_000).user("go");
    let (_, host) = rig.spawn(Provider::OpenCode, Some(NATIVE));
    let runs_on = |model: &str| {
        ChatEvent::Settings(Applied {
            model: Some(model.into()),
            ..Applied::default()
        })
    };
    host.say(runs_on("v/a"));
    host.turn_ended("done");
    rig.one(Request::Close {
        sessions: Vec::new(),
        all: true,
    });

    let refused = send(&rig, Some("v/typo"));
    assert_eq!(refused.spec.model.as_deref(), Some("v/typo"));
    let exit = HostExit {
        code: None,
        stderr_tail: vec!["model v/typo is not one this CLI lists: v/a".into()],
        closed: false,
        at_start: true,
        during_turn: false,
        spawn_failed: false,
    };
    refused.say(ChatEvent::Exit { exit });
    let Response::Waited(report) = rig.one(wait(&[NATIVE])) else {
        panic!("no report")
    };
    let why = report.sessions[0].failure.as_deref().unwrap_or_default();
    assert_eq!(report.code, code::FAILED);
    assert!(
        why.contains("model v/typo is not one this CLI lists: v/a"),
        "{why}"
    );
    assert_eq!(on(&rig), (Some("v/a".into()), None));

    let next = send(&rig, None);
    assert_eq!(next.spec.model, None, "it goes on with its own");
}
