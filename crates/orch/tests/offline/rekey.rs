use std::sync::Arc;

use ccm_domain::Provider;
use claude_code_manager_orch::daemon;
use claude_code_manager_orch::journal::Journal;
use claude_code_manager_orch::machine::Entry;
use claude_code_manager_orch::protocol::{Listing, Request, Response};

use crate::{Rig, script, send, wait};

fn restart(rig: &mut Rig) {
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
    let Response::Listing(listing) = rig.one(Request::Ls) else {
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
    let offline = journal.offline(0);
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
    check_family(&journal.offline(4), "first", "child");
    journal.rekey("first", "second", 5).unwrap();
    journal.rekey("second", "native", 6).unwrap();
    check_family(&journal.offline(7), "native", "child");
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
    let rows = journal.offline(3).sessions;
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
    check_family(&journal.offline(5), "worker", "child");
    assert!(journal.load().iter().all(|s| s.aliases.is_empty()));
    journal.rekey("worker", "native", 6).unwrap();
    check_family(&journal.offline(7), "native", "child");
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
    check_family(&journal.offline(5), "native", "child");
}
