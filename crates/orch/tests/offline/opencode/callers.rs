//! Who a request from an OpenCode session's shell comes from. In a subagent the service names the subagent there, which
//! ccm neither hosts nor lists.

use ccm_core::timing::poll_until;
use ccm_domain::Provider;
use claude_code_manager_core::store::opencode::testkit::Store;
use claude_code_manager_orch::client;
use claude_code_manager_orch::protocol::{LsSpec, Request, Response};

use super::NATIVE;
use crate::attach::workspace::workspace;
use crate::{NEVER, script};

#[test]
fn a_subagent_archives_and_spawns_for_the_session_the_user_started() {
    let (rig, id) = workspace();
    let store = Store::at(&rig.dir.path().join("opencode"));
    let mut top = store.begin(NATIVE, &rig.work(), 1_000);
    let mut child = top.user("go").spawn("ses_child", "look");
    child.spawn("ses_grandchild", "look closer");
    let (session, _host) = rig.spawn(Provider::OpenCode, Some(NATIVE));
    assert_eq!(session, NATIVE);

    let reserve =
        |caller: &str| client::reserve_workspace(&rig.cfg, id.clone(), Some(caller.to_owned()));
    for unrelated in ["ses_unknown", "da50b299-0885-4000-8000-000000000001"] {
        assert!(
            reserve(unrelated).is_err_and(|why| why.contains(NATIVE)),
            "{unrelated}"
        );
    }
    for caller in [NATIVE, "ses_child", "ses_grandchild"] {
        // The daemon ends the last reservation once it has seen its connection close.
        assert!(
            poll_until(NEVER, || {
                let refused = reserve(caller).err();
                assert!(
                    refused.as_ref().is_none_or(|why| why.contains("reserved")),
                    "the turn that archives from {caller} is no other's work: {refused:?}"
                );
                refused.is_none()
            }),
            "{caller}"
        );
    }

    let mut pending = rig.open(Request::Spawn {
        automation: None,
        provider: Provider::Claude,
        // Outside the workspace, whose last reservation may still be held.
        cwd: rig.dir.path().display().to_string(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: Some("ses_grandchild".into()),
    });
    let worker = script::next(&rig.started);
    worker.handshake(None);
    let Some(Ok(Response::Spawned {
        session: spawned, ..
    })) = pending.next()
    else {
        panic!("the spawn was not answered");
    };
    let Response::Listing(list) = rig.one(Request::Ls(LsSpec::default())) else {
        panic!("no listing");
    };
    let row = list.sessions.iter().find(|row| row.session == spawned);
    assert_eq!(
        row.and_then(|row| row.parent.as_deref()),
        Some(NATIVE),
        "{list:?}"
    );
    let told = worker
        .spec
        .env
        .iter()
        .find(|(key, _)| key == "CCM_PARENT_SESSION_ID");
    assert_eq!(told.map(|(_, id)| id.as_str()), Some(NATIVE));
}
