use super::*;
use ccm_domain::backend::projects::{ProjectAction, ProjectActionOutcome, ProjectsCommand};
use claude_code_manager_core::registry::{RegistryStore, testkit};
use claude_code_manager_orch::client;

pub fn workspace() -> (Rig, String) {
    let dir = tempfile::tempdir().unwrap();
    let store = RegistryStore::new(dir.path().join("config"));
    testkit::space(&store, "dev", &dir.path().join("space")).unwrap();
    let (id, w) = store.create("dev", "work", &[]).unwrap();
    std::os::unix::fs::symlink(&w.path, dir.path().join("work")).unwrap();
    (Rig::start_in(dir), id.to_string())
}

fn spawn(rig: &Rig) -> Request {
    Request::Spawn {
        automation: None,
        provider: Provider::Claude,
        cwd: rig.work(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: None,
    }
}

fn archive(ui: &mut Ui, id: &str, ask: u64) -> ProjectActionOutcome {
    ui.backend.send(Command::Projects(ProjectsCommand::Act {
        ask,
        action: ProjectAction::Archive {
            workspace: id.to_owned(),
            force: true,
            pause: false,
        },
    }));
    let Event::ProjectAction { outcome, .. } =
        ui.until(|e| matches!(e, Event::ProjectAction{ask: seen, ..} if *seen == ask))
    else {
        panic!()
    };
    outcome
}

fn local(rig: &Rig) -> Ui {
    Ui::with_attach(
        rig,
        Attach {
            local_preferences: true,
            ..Attach::default()
        },
    )
}

fn denied(rig: &Rig, ui: &mut Ui, warm: &str, cold: &str, fresh: &SessionId, why: &str) {
    for request in [
        spawn(rig),
        send(warm, "warm", true),
        send(cold, "resume", false),
    ] {
        let reply = rig.one(request);
        assert!(
            matches!(&reply, Response::Error {message,..} if message.contains(why)),
            "{reply:?}"
        );
    }
    for session in [
        SessionId::new(warm).unwrap(),
        SessionId::new(cold).unwrap(),
        fresh.clone(),
    ] {
        ui.chat(
            &session,
            ChatCommand::Send {
                prompt: ccm_core::hosts::new_prompt_id(),
                text: "go".into(),
                images: vec![],
                mode: SendMode::Queue,
            },
        );
        ui.until(|e| matches!(e, Event::Failed {error,..} if error.contains(why)));
    }
    assert!(rig.started.try_recv().is_err());
}

#[test]
fn both_transports_refuse_fresh_cold_and_warm_prompts_during_and_after_archive() {
    let (rig, id) = workspace();
    let (warm, host) = rig.spawn(Provider::Claude, None);
    host.turn_ended("done");
    let cold = "aaccccdd-0000-4000-8000-000000000002";
    verbs::claude_session_file(&rig.cfg, &rig.work(), cold);
    let mut ui = local(&rig);
    ui.until(|e| matches!(e,Event::Sessions(rows) if rows.iter().any(|r|r.id.as_str()==cold)));
    let fresh = ui.create(&rig);
    let lease = client::reserve_workspace(&rig.cfg, id.clone(), None).unwrap();
    assert!(
        matches!(archive(&mut ui, &id, 1), ProjectActionOutcome::Failed {error} if error.contains("reserved"))
    );
    assert!(
        matches!(rig.one(Request::Reload), Response::Error{message,..} if message.contains("archive"))
    );
    denied(&rig, &mut ui, &warm, cold, &fresh, "reserved");
    drop(lease);
    assert_eq!(archive(&mut ui, &id, 2), ProjectActionOutcome::Done);
    denied(&rig, &mut ui, &warm, cold, &fresh, "archived");
    assert_eq!(host.prompts().len(), 1);
    ui.backend.detach();
}

#[test]
fn starting_and_busy_sessions_block_both_archivers_except_the_caller() {
    let (rig, id) = workspace();
    let mut ui = local(&rig);
    let mut spawning = rig.open(spawn(&rig));
    let host = script::next(&rig.started);
    let reserve = |exclude| client::reserve_workspace(&rig.cfg, id.clone(), exclude);
    assert!(reserve(None).is_err_and(|e| e.contains("still working")));
    assert!(
        matches!(archive(&mut ui, &id, 1), ProjectActionOutcome::Failed {error} if error.contains("still working"))
    );
    host.handshake(None);
    let Some(Ok(Response::Spawned { session, .. })) = spawning.next() else {
        panic!()
    };
    assert!(reserve(Some("other".into())).is_err_and(|e| e.contains(&session)));
    assert!(
        matches!(archive(&mut ui, &id, 2), ProjectActionOutcome::Failed {error} if error.contains(&session))
    );
    let lease = reserve(Some(session.clone())).unwrap();
    assert!(
        matches!(rig.one(send(&session,"queued",false)),Response::Error{message,..} if message.contains("reserved"))
    );
    drop(lease);
    host.turn_ended("done");
    rig.sync();
    assert!(ccm_core::timing::poll_until(NEVER, || reserve(None).is_ok()));
    ui.backend.detach();
}

#[test]
fn reservation_outlives_idle_timeout_and_ends_on_disconnect() {
    let (mut rig, id) = workspace();
    let lease = client::reserve_workspace(&rig.cfg, id.clone(), None).unwrap();
    rig.advance(90_000);
    rig.sync();
    assert!(
        client::reserve_workspace(&rig.cfg, id.clone(), None)
            .is_err_and(|e| e.contains("reserved"))
    );
    let store = RegistryStore::new(&rig.cfg.config_dir);
    let (other, _) = store.create("dev", "elsewhere", &[]).unwrap();
    drop(client::reserve_workspace(&rig.cfg, other.to_string(), None).unwrap());
    drop(lease);
    assert!(ccm_core::timing::poll_until(NEVER, || {
        client::reserve_workspace(&rig.cfg, id.clone(), None).is_ok()
    }));
    assert!(ccm_core::timing::poll_until(NEVER, || {
        rig.clock.advance(60_000);
        rig.daemon.as_ref().unwrap().finished()
    }));
    rig.exited();
}

#[test]
fn a_link_inside_an_active_workspace_cannot_start_a_host_in_a_reserved_or_archived_one() {
    let (rig, id) = workspace();
    let store = RegistryStore::new(&rig.cfg.config_dir);
    let (_, other) = store.create("dev", "other", &[]).unwrap();
    let shortcut = other.path.join("shortcut");
    std::os::unix::fs::symlink(rig.work(), &shortcut).unwrap();
    let mut request = spawn(&rig);
    if let Request::Spawn { cwd, .. } = &mut request {
        *cwd = shortcut.display().to_string();
    }

    let lease = client::reserve_workspace(&rig.cfg, id.clone(), None).unwrap();
    let owner = store.admit_session(&shortcut).unwrap().1.unwrap();
    assert_eq!(
        owner.to_string(),
        id,
        "resolve the working directory before looking up its workspace"
    );
    assert!(
        matches!(rig.one(request.clone()), Response::Error { message, .. } if message.contains("reserved"))
    );
    store.archive(owner, false).unwrap();
    drop(lease);
    assert!(
        matches!(rig.one(request), Response::Error { message, .. } if message.contains("archived"))
    );
    assert!(rig.started.try_recv().is_err());
}
