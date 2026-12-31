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

/// An archive that follows another on its workspace must not find the first one's reservation still there.
#[test]
fn a_dropped_reservation_is_free_for_the_next_archive() {
    let (rig, id) = workspace();
    for n in 0..200 {
        let lease = client::reserve_workspace(&rig.cfg, id.clone(), None);
        assert!(lease.is_ok(), "reservation {n}: {:?}", lease.err());
    }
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

/// Holds the archive of `id` at its checkouts' locks, before it saves anything.
fn paused_archive(
    config: &std::path::Path,
    id: uuid::Uuid,
) -> (std::fs::File, std::path::PathBuf) {
    let store = RegistryStore::new(config);
    let space = store.load().unwrap().spaces["dev"].clone();
    // Its lock is the first thing an archive waits for that the daemon never takes.
    let file = config.join("registry.json");
    let mut doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    doc["workspaces"][id.to_string()]["repos"] =
        serde_json::json!([{"repo": space.harness, "dir": "kit", "branch": null}]);
    std::fs::write(&file, doc.to_string()).unwrap();
    let held = std::fs::File::create(
        space
            .repo_path(space.harness)
            .with_added_extension("lock"),
    )
    .unwrap();
    held.lock().unwrap();
    (held, space.root.join("w").join(format!("{id}.lock")))
}

#[test]
fn a_replacement_daemon_admits_nothing_where_an_archive_still_runs() {
    let (mut rig, id) = workspace();
    let uuid: uuid::Uuid = id.parse().unwrap();
    let (held, working) = paused_archive(&rig.cfg.config_dir, uuid);
    let archive = {
        let (cfg, store) = (rig.cfg.clone(), RegistryStore::new(&rig.cfg.config_dir));
        let id = id.clone();
        std::thread::spawn(move || {
            let lease = client::reserve_workspace(&cfg, id, None).unwrap();
            let result = store.archive(uuid, false);
            drop(lease);
            result
        })
    };
    assert!(ccm_core::timing::poll_until(NEVER, || {
        std::fs::File::open(&working).is_ok_and(|f| f.try_lock().is_err())
    }));
    rig.daemon.take().unwrap().shutdown().unwrap();
    crate::rekey::restart(&mut rig);
    let reply = rig.one(spawn(&rig));
    assert!(
        matches!(&reply, Response::Error { message, .. } if message.contains("reserved for archive")),
        "{reply:?}"
    );
    drop(held);
    archive.join().unwrap().unwrap();
    let reply = rig.one(spawn(&rig));
    assert!(
        matches!(&reply, Response::Error { message, .. } if message.contains("is archived")),
        "{reply:?}"
    );
    assert!(rig.started.try_recv().is_err());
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

#[test]
fn undo_of_a_removed_todo_reports_its_id_over_the_socket() {
    use ccm_domain::backend::todos::{TodoCommand, TodoOutcome, UndoReceipt};
    use claude_code_manager_core::todos::{Actor, NewTodo, Target, TodoStore};
    let (rig, _) = workspace();
    let mut ui = local(&rig);
    let store = TodoStore::new(&rig.cfg.config_dir);
    let item = store
        .add(NewTodo {
            title: "Work",
            target: Some(Target::Space("dev".into())),
            parent: None,
            actor: Actor::default(),
            body: None,
            tags: &[],
            after: &[],
            attachments: &[],
            claim: false,
        })
        .unwrap();
    let receipt = store
        .done(&item.id, Actor::default())
        .unwrap()
        .receipt
        .unwrap();
    store.rm(&item.id).unwrap();
    ui.backend.send(Command::Todo {
        ask: 17,
        actor: Default::default(),
        command: Box::new(TodoCommand::Undo(UndoReceipt(
            serde_json::to_string(&receipt).unwrap(),
        ))),
    });
    assert_eq!(
        ui.until(|e| matches!(e, Event::TodoResult { ask: 17, .. })),
        Event::TodoResult {
            ask: 17,
            outcome: TodoOutcome::UndoStale { id: item.id }
        }
    );
    ui.backend.detach();
}

#[test]
fn nested_todos_round_trip_over_the_local_socket() {
    use ccm_domain::backend::todos::*;
    let (rig, workspace) = workspace();
    let mut ui = local(&rig);
    let mut ask = 0;
    let mut request = |command| {
        ask += 1;
        ui.backend.send(Command::Todo {
            ask,
            actor: Default::default(),
            command: Box::new(command),
        });
        let Event::TodoResult { outcome, .. } =
            ui.until(|e| matches!(e, Event::TodoResult { ask: n, .. } if *n == ask))
        else {
            panic!()
        };
        let doc = ui
            .queue
            .iter()
            .rev()
            .find_map(|e| match e {
                Event::Todos(doc) => Some(doc.clone()),
                _ => None,
            })
            .unwrap();
        (outcome, doc.items)
    };
    let add = |title: &str, scope, parent| TodoCommand::Add {
        title: title.into(),
        scope,
        parent,
        tags: vec![],
        body: None,
        after: vec![],
        claim: false,
    };
    let (_, roots) = request(add("root", TodoScope::Space("dev".into()), None));
    let root = roots[0].id.clone();
    let (_, rows) = request(add("child", TodoScope::All, Some(root.clone())));
    assert_eq!(rows[1].parent.as_ref(), Some(&root));
    let child = rows[1].id.clone();
    let (_, rows) = request(add("target", TodoScope::Workspace(workspace.clone()), None));
    let attach = TodoCommand::Reparent {
        id: root.clone(),
        parent: Some(rows[2].id.clone()),
    };
    let (saved, moved) = request(attach);
    assert_eq!(moved[1].workspace.as_ref(), Some(&workspace));
    assert_eq!(moved[0].parent.as_ref(), Some(&rows[2].id));
    let TodoOutcome::Saved {
        receipt: Some(receipt),
        ..
    } = saved
    else {
        panic!("{saved:?}")
    };
    let (_, restored) = request(TodoCommand::Undo(receipt));
    assert!(restored[0].parent.is_none() && restored[1].workspace.is_none());
    let (saved, _) = request(TodoCommand::Move {
        id: root.clone(),
        revision: restored[0].revision.clone(),
        scope: TodoScope::Workspace(workspace),
    });
    let TodoOutcome::Saved {
        receipt: Some(receipt),
        ..
    } = saved
    else {
        panic!("{saved:?}")
    };
    let (_, detached) = request(TodoCommand::Reparent {
        id: child,
        parent: None,
    });
    assert!(detached[1].parent.is_none());
    assert_eq!(
        request(TodoCommand::Undo(receipt)).0,
        TodoOutcome::UndoStale { id: root }
    );
}
