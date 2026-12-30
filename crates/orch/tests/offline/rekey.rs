use std::sync::Arc;

use ccm_domain::Provider;
use claude_code_manager_orch::clock::Clock;
use claude_code_manager_orch::daemon;
use claude_code_manager_orch::journal::Journal;
use claude_code_manager_orch::machine::Entry;
use claude_code_manager_orch::protocol::{Listing, LsSpec, Request, Response, State};

use crate::{Rig, script, send, wait};

pub fn restart(rig: &mut Rig) {
    let (factory, started) = script::Factory::new();
    rig.started = started;
    rig.daemon =
        Some(daemon::start(rig.cfg.clone(), Arc::new(rig.clock.clone()), Some(factory)).unwrap());
}

fn shutdown(rig: &mut Rig) {
    assert!(matches!(
        rig.one(Request::Close {
            sessions: vec![],
            all: true
        }),
        Response::Closed { .. }
    ));
    rig.advance(rig.cfg.timers.daemon_idle_ms);
    rig.exited();
}

fn listing(rig: &Rig) -> Listing {
    let Response::Listing(listing) = rig.one(Request::Ls(Default::default())) else {
        panic!("expected a listing")
    };
    assert!(!listing.offline);
    listing
}

fn check_family(listing: &Listing, parent: &str, child: &str) {
    let rows = &listing.sessions;
    assert_eq!(rows.len(), 2, "only the parent and child belong in ls");
    assert!(rows.iter().any(|row| row.session == parent));
    let row = rows.iter().find(|row| row.session == child).unwrap();
    assert_eq!(
        row.parent.as_deref(),
        Some(parent),
        "resolve the worker's CCM_SESSION_ID through the journal"
    );
}

#[test]
fn rekey_keeps_the_worker_as_parent_offline_and_after_restart() {
    let mut rig = Rig::start();
    let (native, worker) = rig.spawn(Provider::Codex, Some("codex-native"));
    let minted = &worker
        .spec
        .env
        .iter()
        .find(|(k, _)| k == "CCM_SESSION_ID")
        .unwrap()
        .1;
    assert_ne!(minted, &native);
    let mut pending = rig.open(Request::Spawn {
        automation: None,
        provider: Provider::Claude,
        cwd: rig.work(),
        prompt: "go".into(),
        model: None,
        effort: None,
        parent: Some(minted.clone()),
    });
    let host = script::next(&rig.started);
    host.handshake(None);
    let Some(Ok(Response::Spawned { session: child, .. })) = pending.next() else {
        panic!("no spawn")
    };
    check_family(&listing(&rig), &native, &child);
    worker.turn_ended("done");
    host.turn_ended("done");
    shutdown(&mut rig);

    let journal = Journal::new(&rig.cfg.state_dir);
    let offline = journal.offline(0, Default::default());
    assert!(offline.offline);
    check_family(&offline, &native, &child);

    assert!(
        !rig.cfg
            .state_dir
            .join("journal")
            .join(format!("{minted}.jsonl"))
            .exists()
    );
    restart(&mut rig);
    check_family(&listing(&rig), &native, &child);
    let Response::Waited(report) = rig.one(wait(&[minted])) else {
        panic!("recover the alias for requests naming the minted id")
    };
    assert_eq!(report.sessions[0].session, native);
    assert!(matches!(
        rig.one(send(&child, "again", false)),
        Response::Sent { .. }
    ));
    let resumed = script::next(&rig.started);
    assert!(
        resumed
            .spec
            .env
            .contains(&("CCM_PARENT_SESSION_ID".into(), native))
    );
    shutdown(&mut rig);
}

fn spawned(parent: Option<&str>) -> Entry {
    Entry::Spawned {
        automation: None,
        provider: Provider::Agy,
        cwd: "/w".into(),
        model: None,
        effort: None,
        parent: parent.map(str::to_owned),
    }
}

#[test]
fn legacy_forwarding_files_resolve_through_a_renamed_journal() {
    let mut rig = Rig::start();
    shutdown(&mut rig);
    let journal = Journal::new(&rig.cfg.state_dir);
    journal.append("child", 1, spawned(Some("minted"))).unwrap();
    journal.append("first", 2, spawned(None)).unwrap();
    let stub = rig.cfg.state_dir.join("journal/minted.jsonl");
    let record = r#"{"at_ms":3,"event":"rekeyed","to":"first"}"#;
    std::fs::write(&stub, record).unwrap();
    check_family(&journal.offline(4, Default::default()), "first", "child");
    journal.rekey("first", "second", 5).unwrap();
    journal.rekey("second", "native", 6).unwrap();
    check_family(&journal.offline(7, Default::default()), "native", "child");
    restart(&mut rig);
    check_family(&listing(&rig), "native", "child");
    for id in ["minted", "first", "second"] {
        let Response::Waited(report) = rig.one(wait(&[id])) else {
            panic!("restore the journal alias for {id}")
        };
        assert_eq!(report.sessions[0].session, "native");
    }
    shutdown(&mut rig);
    assert_eq!(std::fs::read_to_string(stub).unwrap(), record);
}

#[test]
fn missing_targets_and_cycles_leave_unresolved_parents_intact() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal::new(dir.path());
    for (from, to) in [
        ("lost", "missing"),
        ("a", "b"),
        ("b", "a"),
        ("self", "self"),
    ] {
        journal
            .append(from, 1, Entry::Rekeyed { to: to.into() })
            .unwrap();
        journal
            .append(&format!("child-{from}"), 2, spawned(Some(from)))
            .unwrap();
    }
    let rows = journal.offline(3, Default::default()).sessions;
    assert_eq!(rows.len(), 4);
    for row in rows {
        assert_eq!(row.session, format!("child-{}", row.parent.unwrap()));
    }
}

#[test]
fn the_rename_commits_history_and_alias_together() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal::new(dir.path());
    journal.append("worker", 1, spawned(None)).unwrap();
    journal.append("child", 2, spawned(Some("worker"))).unwrap();
    journal.rekey("worker", "worker", 3).unwrap();
    assert_eq!(journal.records("worker").len(), 1);
    journal
        .append(
            "worker",
            4,
            Entry::RekeyedFrom {
                from: "worker".into(),
            },
        )
        .unwrap();
    check_family(&journal.offline(5, Default::default()), "worker", "child");
    assert!(journal.load().iter().all(|s| s.aliases.is_empty()));
    journal.rekey("worker", "native", 6).unwrap();
    check_family(&journal.offline(7, Default::default()), "native", "child");
    let saved = journal.load();
    assert_eq!(saved[1].aliases, ["worker"]);
    assert_eq!(saved[1].at_ms, 1);
}

#[test]
fn an_existing_native_journal_keeps_both_histories_and_only_one_row() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal::new(dir.path());
    journal.append("old", 1, spawned(None)).unwrap();
    journal.append("native", 2, spawned(None)).unwrap();
    journal.append("child", 3, spawned(Some("old"))).unwrap();
    let native = journal.records("native");
    journal.rekey("old", "native", 4).unwrap();
    assert_eq!(journal.records("native"), native);
    assert_eq!(journal.records("old")[0].entry, spawned(None));
    check_family(&journal.offline(5, Default::default()), "native", "child");
}

#[test]
fn startup_prunes_only_expired_inactive_journals_and_preserves_parent_chains() {
    use claude_code_manager_orch::lock;

    let mut rig = Rig::start();
    shutdown(&mut rig);
    let j = Journal::new(&rig.cfg.state_dir);
    rig.cfg.timers.journal_ttl_ms = 100;
    let now = rig.clock.now();
    for (id, state) in [
        ("old", State::Cold),
        ("idle", State::Idle),
        ("failed", State::Failed),
        ("running", State::Running),
        ("asking", State::AwaitingInput),
        ("starting", State::Starting),
        ("working", State::BackgroundWork),
        ("locked", State::BackgroundWork),
    ] {
        let parent = match id {
            "running" => Some("alias"),
            "working" => Some("working-parent"),
            _ => None,
        };
        j.append(id, 1, spawned(parent)).unwrap();
        j.append(id, 2, Entry::State { state }).unwrap();
    }
    let _held = lock::sessions(&rig.cfg).acquire("locked").unwrap();
    j.append("working-parent", 1, spawned(None)).unwrap();
    j.append("grandparent", 1, spawned(None)).unwrap();
    j.append("parent", 1, spawned(Some("grandparent"))).unwrap();
    j.append(
        "alias",
        1,
        Entry::Rekeyed {
            to: "parent".into(),
        },
    )
    .unwrap();
    j.append("older", 1, spawned(None)).unwrap();
    j.append("recent", now - 99, spawned(Some("older")))
        .unwrap();
    j.append("boundary", now - 100, spawned(None)).unwrap();
    assert_eq!(j.offline(now, Default::default()).sessions.len(), 14);

    restart(&mut rig);
    let rows = listing(&rig).sessions;
    for id in ["old", "idle", "failed", "working", "working-parent"] {
        assert!(
            !rig.cfg
                .state_dir
                .join(format!("journal/{id}.jsonl"))
                .exists(),
            "{id}"
        );
        assert!(!rows.iter().any(|r| r.session == id));
    }
    for id in [
        "locked",
        "grandparent",
        "parent",
        "running",
        "asking",
        "starting",
        "older",
        "recent",
        "boundary",
    ] {
        assert!(!j.records(id).is_empty(), "{id}");
        assert!(rows.iter().any(|r| r.session == id), "{id}");
    }
    let running = rows.iter().find(|r| r.session == "running").unwrap();
    assert_eq!(running.parent.as_deref(), Some("parent"));
    assert_eq!(running.state, State::Failed);
    assert!(matches!(
        j.records("running").last().unwrap().entry,
        Entry::Interrupted
    ));
    let live = rig.one(Request::Ls(LsSpec {
        live: true,
        limit: None,
    }));
    assert!(matches!(live, Response::Listing(l) if l.sessions.is_empty()));
    shutdown(&mut rig);
}

#[test]
fn restart_keeps_the_same_longest_failed_session_first_online_and_offline() {
    let mut rig = Rig::start();
    shutdown(&mut rig);
    let journal = Journal::new(&rig.cfg.state_dir);
    for (id, at, state) in [
        ("interrupted", 10, State::Running),
        ("failed", 20, State::Failed),
    ] {
        journal.append(id, 1, spawned(None)).unwrap();
        journal.append(id, at, Entry::State { state }).unwrap();
    }

    restart(&mut rig);
    let spec = LsSpec {
        live: false,
        limit: Some(1),
    };
    let Response::Listing(online) = rig.one(Request::Ls(spec)) else {
        panic!("expected a listing")
    };
    assert_eq!(online.sessions.len(), 1);
    let first = &online.sessions[0];
    assert_eq!(first.session, "interrupted");
    assert_eq!(first.state, State::Failed);
    assert_eq!(first.elapsed_ms, rig.clock.now() - 10);
    shutdown(&mut rig);

    let offline = journal.offline(rig.clock.now(), spec);
    assert_eq!(offline.sessions.len(), 1);
    assert_eq!(
        offline.sessions[0].session, first.session,
        "replaying an interruption must preserve the last activity time for ls --limit"
    );
    assert_eq!(offline.sessions[0].elapsed_ms, rig.clock.now() - 10);

    rig.cfg.timers.journal_ttl_ms = rig.cfg.timers.daemon_idle_ms;
    restart(&mut rig);
    let retained = listing(&rig);
    assert_eq!(retained.sessions.len(), 1);
    assert_eq!(
        retained.sessions[0].session, first.session,
        "retention must count the interruption marker even when ls ignores its timestamp"
    );
    shutdown(&mut rig);
}

fn parents(rig: &Rig) -> serde_json::Value {
    let path = rig.cfg.config_dir.join("spawn-parents.json");
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(doc["version"], 1);
    doc["parents"].clone()
}

#[test]
fn spawn_parents_follow_both_handshakes_and_survive_shutdown() {
    let mut rig = Rig::start();
    let spawn = |parent| {
        rig.open(Request::Spawn {
            automation: None,
            provider: Provider::Codex,
            cwd: rig.work(),
            prompt: "go".into(),
            model: None,
            effort: None,
            parent,
        })
    };
    let mut root = spawn(None);
    let parent = script::next(&rig.started);
    let minted = parent.spec.session.to_string();
    let mut pending = spawn(Some(minted.clone()));
    let child = script::next(&rig.started);
    let key = child.spec.session.to_string();
    assert_eq!(parents(&rig), serde_json::json!({(key): minted}));
    child.handshake(Some("worker"));
    assert!(
        matches!(pending.next(), Some(Ok(Response::Spawned { session, .. })) if session == "worker")
    );
    assert_eq!(parents(&rig), serde_json::json!({"worker": minted}));
    parent.handshake(Some("root"));
    assert!(
        matches!(root.next(), Some(Ok(Response::Spawned { session, .. })) if session == "root")
    );
    assert_eq!(parents(&rig), serde_json::json!({"worker":"root"}));
    parent.turn_ended("done");
    child.turn_ended("done");
    shutdown(&mut rig);
    assert_eq!(parents(&rig), serde_json::json!({"worker":"root"}));
}

#[test]
fn spawn_parents_backfill_before_seven_day_pruning_and_survive_an_empty_restart() {
    let mut rig = Rig::start();
    shutdown(&mut rig);
    let j = Journal::new(&rig.cfg.state_dir);
    j.append("root-launch", 1, spawned(None)).unwrap();
    j.append("child-launch", 2, spawned(Some("root-launch")))
        .unwrap();
    let leaf = "aabbccdd-0000-4000-8000-000000000025";
    crate::verbs::claude_session_file(&rig.cfg, &rig.work(), leaf);
    j.append(leaf, 3, spawned(Some("child-launch"))).unwrap();
    j.rekey("root-launch", "native", 4).unwrap();
    j.rekey("native", "root", 5).unwrap();
    j.append(
        "child",
        6,
        Entry::Known {
            provider: Provider::Agy,
            cwd: "/w".into(),
        },
    )
    .unwrap();
    j.rekey("child-launch", "child", 7).unwrap();
    rig.clock.advance(7 * 86_400_000);
    restart(&mut rig);
    let expected = serde_json::json!({"child":"root", (leaf):"child"});
    assert_eq!(parents(&rig), expected);
    assert!(
        std::fs::read_dir(rig.cfg.state_dir.join("journal"))
            .unwrap()
            .next()
            .is_none()
    );
    shutdown(&mut rig);
    restart(&mut rig);
    assert_eq!(parents(&rig), expected);
    crate::attach::check_listed_parent(&rig, leaf, "child");
    shutdown(&mut rig);
}

#[test]
fn a_failed_backfill_keeps_the_only_copy_for_retry() {
    let mut rig = Rig::start();
    shutdown(&mut rig);
    let j = Journal::new(&rig.cfg.state_dir);
    j.append("worker", 1, spawned(Some("parent"))).unwrap();
    rig.clock.advance(7 * 86_400_000);
    let blocked = rig.cfg.config_dir.join("spawn-parents.json");
    std::fs::create_dir(&blocked).unwrap();
    restart(&mut rig);
    assert!(!j.records("worker").is_empty());
    shutdown(&mut rig);
    std::fs::remove_dir(blocked).unwrap();
    restart(&mut rig);
    assert_eq!(parents(&rig), serde_json::json!({"worker":"parent"}));
    assert!(j.records("worker").is_empty());
    shutdown(&mut rig);
}
