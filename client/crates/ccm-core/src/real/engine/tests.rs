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
    let exited = Event::Warnings(vec!["the host exited".into()]);
    let answered = Event::Warnings(vec!["the delete answered".into()]);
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
