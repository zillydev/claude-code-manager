use super::*;
use crate::hosts::wall_clock;
use crate::persist::ConfigDir;
use crate::real::{EnvRoots, LoginEnv};
use std::time::Duration;

fn daemon(dir: &std::path::Path) -> HostEngine {
    let roots = EnvRoots {
        claude_root: dir.join("claude"),
        claude_config_dir: None,
        agy_root: dir.join("agy"),
        agy_home: Err("no agy here".into()),
        codex_root: dir.join("codex"),
        opencode: None,
    };
    let config = RealConfig::headless(
        roots,
        ConfigDir::new(dir.join("config")),
        Some(dir.to_owned()),
        Arc::new(LoginEnv::with_path(None)),
        wall_clock(),
    );
    HostEngine::daemon(config, None, "test", Arc::new(|| {})).unwrap()
}

/// A daemon observes host events only as it drains, so a barrier queued behind a closed host's exit answers only once
/// that exit is in the outbox: what the delete sends after it can never overtake it.
#[test]
fn what_follows_a_barrier_reaches_the_outbox_after_every_host_event_queued_before_it() {
    let dir = tempfile::tempdir().unwrap();
    let engine = daemon(dir.path());
    let failed = |what: &str| Event::Failed { what: what.into(), error: String::new() };
    let (exited, answered) = (failed("the host exited"), failed("the delete answered"));
    engine.shared.host_events.send(HostBatch::Events(vec![exited.clone()])).unwrap();
    let (shared, answer) = (Arc::clone(&engine.shared), answered.clone());
    let waiter = std::thread::spawn(move || {
        let observed = shared.host_barrier(Instant::now() + Duration::from_secs(10));
        shared.push([answer]);
        observed
    });
    let mut seen = Vec::new();
    while !seen.contains(&answered) {
        seen.extend(engine.drain());
        std::thread::yield_now();
    }
    assert!(waiter.join().unwrap(), "the barrier was observed, not timed out");
    let at = |e: &Event| seen.iter().position(|s| s == e);
    assert!(at(&exited) < at(&answered), "{seen:?}");
    engine.shutdown();
}

/// A daemon stuck short of its next drain still polls: the lists it queues must replace each other, not pile up.
#[test]
fn an_undrained_engine_holds_one_session_list_however_often_the_store_changes() {
    let dir = tempfile::tempdir().unwrap();
    let engine = daemon(dir.path());
    let project = dir.path().join("claude/projects/-w");
    std::fs::create_dir_all(&project).unwrap();
    let ticking = lock(&engine.shared.tick_lock);
    engine.drain();
    for n in 0..20 {
        let id = format!("01a26000-0000-7000-8000-{n:012}");
        let line = serde_json::json!({
            "type": "user", "uuid": format!("u{n}"), "sessionId": id, "cwd": "/w", "timestamp": "2026-12-31T00:00:00Z",
            "message": {"role": "user", "content": "hello"},
        });
        std::fs::write(project.join(format!("{id}.jsonl")), format!("{line}\n")).unwrap();
        engine.shared.refresh(false);
    }
    let lists: Vec<_> =
        engine.drain().into_iter().filter_map(|e| if let Event::Sessions(rows) = e { Some(rows.len()) } else { None }).collect();
    assert_eq!(lists, [20], "only the newest list is worth keeping");
    drop(ticking);
    engine.shutdown();
}

/// A daemon with an untitled workspace, its id and its folder.
fn with_workspace(dir: &std::path::Path) -> (HostEngine, String, String) {
    use claude_code_manager_core::registry::{RegistryStore, testkit};
    let engine = daemon(dir);
    let store = RegistryStore::new(dir.join("config"));
    testkit::space(&store, "dev", dir).unwrap();
    let (id, project) = store.create("dev", "", &[]).unwrap();
    engine.shared.sync_projects();
    (engine, id.to_string(), project.path.display().to_string())
}

fn chat(session: &SessionId, event: ChatEvent) -> Event {
    Event::Chat(ccm_domain::backend::ChatEnvelope { session: session.clone(), host: 1, seq: 1, event })
}

#[test]
fn a_hosts_first_title_names_the_workspace_it_was_made_in_under_whatever_id_it_ends_up() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, id, cwd) = with_workspace(dir.path());
    let [minted, kept] = ["minted", "kept"].map(|s| SessionId::new(s).unwrap());
    let named = |name: &str| chat(&kept, ChatEvent::Named { name: name.into() });
    let events = vec![
        Event::SessionCreated { session: minted.clone(), cwd, branch: None, ask: 1 },
        Event::SessionRekeyed { from: minted, to: kept.clone() },
        named("Fix login flow"),
    ];
    engine.shared.host_events.send(HostBatch::Events(events)).unwrap();
    let mut seen = Vec::new();
    let name = |seen: &[Event]| {
        let last = seen.iter().rev().find_map(|e| if let Event::Projects(doc) = e { Some(doc.clone()) } else { None });
        last.and_then(|doc| doc.workspace(&id).map(|p| p.name.clone())).unwrap_or_default()
    };
    assert!(timing::poll_until(Duration::from_secs(20), || {
        seen.extend(engine.drain());
        name(&seen) == "Fix login flow"
    }));
    engine.shared.host_events.send(HostBatch::Events(vec![named("A later title")])).unwrap();
    engine.drain();
    assert!(timing::poll_until(Duration::from_secs(20), || !engine.pending()));
    assert_eq!(engine.shared.sync_projects().workspace(&id).map(|p| p.name.as_str()), Some("Fix login flow"));
    engine.shutdown();
}

#[test]
fn only_the_desktop_beside_the_registry_reads_or_changes_it() {
    use ccm_domain::backend::{ProjectAction, ProjectActionOutcome, ProjectsCommand};
    let dir = tempfile::tempdir().unwrap();
    let (engine, id, _) = with_workspace(dir.path());
    let rename =
        Command::Projects(ProjectsCommand::Act { ask: 4, action: ProjectAction::Rename { workspace: id.clone(), name: "Mine".into() } });
    let (mut remote, mut local) = (engine.attach(1), engine.attach(2));
    local.use_local_preferences();
    remote.send(rename.clone());
    remote.send(Command::Projects(ProjectsCommand::Load));
    let refused = remote.drain();
    assert!(
        matches!(refused.as_slice(), [Event::ProjectAction { ask: 4, outcome: ProjectActionOutcome::Failed { .. } }, Event::Failed { .. }]),
        "{refused:?}"
    );
    let mut sent = Event::Projects((*engine.shared.sync_projects()).clone());
    assert!(!remote.localize(&mut sent) && local.localize(&mut sent), "a broadcast stops at another machine's desktop");
    assert_eq!(engine.shared.sync_projects().workspace(&id).map(|p| p.name.as_str()), Some(""));

    local.send(rename);
    let mut answered = Vec::new();
    assert!(timing::poll_until(Duration::from_secs(20), || {
        answered.extend(local.drain());
        !answered.is_empty()
    }));
    assert_eq!(answered, [Event::ProjectAction { ask: 4, outcome: ProjectActionOutcome::Done }]);
    assert_eq!(engine.shared.sync_projects().workspace(&id).map(|p| p.name.as_str()), Some("Mine"));
    engine.shutdown();
}

#[test]
fn todo_lane_orders_writes_and_reloads_both_files_without_losing_good_rows() {
    use ccm_domain::backend::todos::*;
    use claude_code_manager_core::registry::{Edit, RegistryStore};
    use claude_code_manager_core::todos::{Change, TodoStore};
    let dir = tempfile::tempdir().unwrap();
    let (engine, workspace, _) = with_workspace(dir.path());
    let config = dir.path().join("config");
    let mut local = engine.attach(1);
    local.use_local_preferences();
    let mut remote = engine.attach(2);
    let command = |ask, command| Command::Todo { ask, actor: Default::default(), command: Box::new(command) };
    let add = command(
        1,
        TodoCommand::Add {
            parent: None,
            scope: TodoScope::Workspace(workspace.clone()),
            title: "alpha".into(),
            body: None,
            tags: vec![],
            after: vec![],
            claim: false,
        },
    );
    remote.send(add.clone());
    assert!(matches!(remote.drain().as_slice(), [Event::Failed { .. }]));
    local.send(add);
    let wait = |client: &super::super::EngineClient, ask| {
        let mut events = vec![];
        assert!(timing::poll_until(Duration::from_secs(10), || {
            events.extend(client.drain());
            events.iter().any(|e| matches!(e,Event::TodoResult{ask:n,..} if *n==ask))
        }));
        events
    };
    let events = wait(&local, 1);
    let Event::Todos(d) = &events[0] else { panic!("{events:?}") };
    let id = d.items[0].id.clone();
    for (ask, base) in [(2, "alpha"), (3, "alpha")] {
        local.send(command(ask, TodoCommand::EditTitle { id: id.clone(), base: base.into(), title: format!("title {ask}") }));
    }
    let events = wait(&local, 3);
    assert!(matches!(events.last(),Some(Event::TodoResult{outcome:TodoOutcome::Conflict{current},..}) if current.title=="title 2"));
    let store = TodoStore::new(&config);
    store.change(&id, Default::default(), Change::Note("external")).unwrap();
    let poll = || {
        let mut latest = None;
        assert!(timing::poll_until(Duration::from_secs(10), || {
            engine.shared.poll_todos();
            latest = local.drain().into_iter().rev().find_map(|e| if let Event::Todos(doc) = e { Some(doc) } else { None });
            latest.is_some()
        }));
        latest.unwrap()
    };
    assert_eq!(poll().items[0].notes[0].text, "external");
    RegistryStore::new(&config).edit(workspace.parse().unwrap(), Edit::Rename("Renamed")).unwrap();
    let valid = poll();
    assert_eq!(valid.items[0].workspace_name.as_deref(), Some("Renamed"));
    let path = config.join("todos.json");
    let bytes = std::fs::read(&path).unwrap();
    // An in-place rewrite can publish an extra empty-file error to the asynchronous reader.
    let replace = |data: &[u8]| {
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, data).unwrap();
        std::fs::rename(tmp, &path).unwrap();
    };
    replace(b"not json");
    let bad = poll();
    assert!(bad.error.is_some());
    assert_eq!(bad.items, valid.items);
    replace(&bytes);
    assert_eq!(poll(), valid);
    assert!(remote.drain().is_empty());
    engine.shutdown();
}
