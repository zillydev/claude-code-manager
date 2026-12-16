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
