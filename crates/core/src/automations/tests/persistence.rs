use super::*;
use crate::{
    automations::{history::Entry, Extra},
    registry::{testkit, ArchiveResult, RegistryStore},
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs::{self, File},
    sync::Barrier,
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

fn fixture() -> (TempDir, RegistryStore, Uuid) {
    let dir = tempfile::tempdir().unwrap();
    let reg = RegistryStore::new(dir.path().join("config"));
    testkit::space(&reg, "dev", &dir.path().join("space")).unwrap();
    let (id, _) = reg.init_automation("dev", "daily", None).unwrap();
    reg.automations().apply(id, config(), 100).unwrap();
    (dir, reg, id)
}

#[test]
fn nested_extensions_survive_edits_and_future_versions_are_untouched() {
    let (_dir, reg, id) = fixture();
    let db = reg.automations();
    db.claim_manual(id, Uuid::nil()).unwrap();
    let mut data = json!(db.load().unwrap());
    let key = id.to_string();
    let item = &mut data["automations"][&key];
    item["active"]["reports"] = json!([{"summary":"hello","outcome":"attention","future":9}]);
    item["active"]["sessions"] = json!([{"session":"abc","attempt":1,"future":9}]);
    item["unresolved"] = json!([{"run_id":Uuid::nil(),"at_ms":100,"report":{"summary":"notice","outcome":"attention","future":9},"future":9}]);
    for sub in [
        "",
        "/applied",
        "/applied/config",
        "/applied/config/policy",
        "/applied/config/schedule/0",
        "/active",
        "/active/config",
        "/active/config/config/policy",
    ] {
        item.pointer_mut(sub).unwrap()["future"] = json!(9);
    }
    data["future"] = json!({"v":1});
    let path = db.path();
    fs::write(&path, data.to_string()).unwrap();
    db.apply(id, config(), 180).unwrap();
    db.enable(id, 200).unwrap();
    let saved = json!(db.load().unwrap());
    let mut expected = data.clone();
    let item = &mut expected["automations"][&key];
    item["enabled"] = json!(true);
    item["consumed"] = json!(200);
    item["last_enabled_at"] = json!(200);
    item["active"]["reports"][0]["key"] = Value::Null;
    item["unresolved"][0]["report"]["key"] = Value::Null;
    assert_eq!(saved, expected);
    data["version"] = json!(2);
    data["automations"] = json!("new format");
    fs::write(&path, data.to_string()).unwrap();
    assert!(db
        .enable(id, 300)
        .unwrap_err()
        .to_string()
        .contains("version 2"));
    assert!(reg.archive(id, true).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), data.to_string());
}

#[test]
fn force_pauses_before_archive_and_restore_never_enables_or_rewinds() {
    let (_dir, reg, id) = fixture();
    let db = reg.automations();
    let future = Utc::now().timestamp_millis() + 3_600_000;
    db.enable(id, future).unwrap();
    assert!(reg
        .archive(id, false)
        .unwrap_err()
        .to_string()
        .contains("--force"));
    assert!(db.load().unwrap().automations[&id].enabled);
    assert!(matches!(
        reg.archive(id, true).unwrap(),
        ArchiveResult::Archived(..)
    ));
    assert!(!db.load().unwrap().automations[&id].enabled);
    assert!(db.enable(id, future + 1).is_err());
    assert!(db.claim_manual(id, Uuid::nil()).is_err());
    reg.unarchive(id).unwrap();
    let data = db.load().unwrap();
    let r = &data.automations[&id];
    assert!(!r.enabled);
    assert_eq!(r.consumed, Some(future));
    db.claim_manual(id, Uuid::nil()).unwrap();
    assert!(reg
        .archive(id, true)
        .unwrap_err()
        .to_string()
        .contains("active run"));
    assert!(reg.load().unwrap().workspaces[&id].archived_at.is_none());
}

#[test]
fn archive_holds_workspace_repos_registry_and_todos_before_automations() {
    let (dir, reg, id) = fixture();
    let db = reg.automations();
    let root = dir.path().join("config");
    let registry = root.join("registry.json");
    let mut snapshot = reg.load().unwrap();
    let harness = snapshot.spaces["dev"].harness;
    snapshot
        .workspaces
        .get_mut(&id)
        .unwrap()
        .repos
        .push(crate::registry::Link {
            repo: harness,
            dir: "kit".into(),
            branch: None,
        });
    fs::write(registry, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    let lock = File::open(db.path().with_added_extension("lock")).unwrap();
    lock.lock().unwrap();
    thread::scope(|s| {
        let writer = s.spawn(|| reg.archive(id, false));
        let files = [
            dir.path().join(format!("space/w/{id}.lock")),
            dir.path().join(format!("space/repos/{harness}.lock")),
            root.join("registry.json.lock"),
            root.join("todos.json.lock"),
        ];
        let until = Instant::now() + Duration::from_secs(5);
        let mut held = false;
        while Instant::now() < until {
            if files.iter().rev().all(|path| {
                File::open(path)
                    .is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
            }) {
                held = true;
                break;
            }
            thread::yield_now();
        }
        drop(lock);
        assert!(held, "archive must take the automation lock last");
        assert!(matches!(
            writer.join().unwrap().unwrap(),
            ArchiveResult::Archived(..)
        ));
    });
}

#[test]
fn archive_claim_enable_and_cleanup_serialize_on_the_registry() {
    for _ in 0..12 {
        let (_dir, reg, id) = fixture();
        let db = reg.automations();
        db.enable(id, 101).unwrap();
        let barrier = Barrier::new(4);
        thread::scope(|scope| {
            let archive = scope.spawn(|| {
                barrier.wait();
                reg.archive(id, true)
            });
            let claim = scope.spawn(|| {
                barrier.wait();
                db.claim(id, Slot::new(id, 1, 200, None), Uuid::now_v7(), 200)
            });
            let cleanup = scope.spawn(|| {
                barrier.wait();
                db.clean_orphans()
            });
            barrier.wait();
            let _ = db.enable(id, 150);
            assert_eq!(cleanup.join().unwrap().unwrap(), 0);
            let archived = archive.join().unwrap().is_ok();
            let claimed = claim
                .join()
                .unwrap()
                .is_ok_and(|c| c.decision == Decision::Claimed);
            let snapshot = db.load().unwrap();
            let r = &snapshot.automations[&id];
            assert_ne!(archived, claimed);
            assert_eq!(r.active.is_some(), claimed);
            assert_eq!(
                reg.load().unwrap().workspaces[&id].archived_at.is_some(),
                archived
            );
            assert!(!archived || !r.enabled);
        });
    }
}

#[test]
fn cleanup_racing_publication_keeps_exactly_the_published_drafts() {
    let (_dir, reg, id) = fixture();
    let db = reg.automations();
    db.draft(Uuid::nil()).unwrap();
    let barrier = Barrier::new(2);
    thread::scope(|s| {
        s.spawn(|| {
            barrier.wait();
            for i in 0..8 {
                reg.init_automation("dev", &format!("test{i}"), None)
                    .unwrap();
            }
        });
        barrier.wait();
        for _ in 0..8 {
            db.clean_orphans().unwrap();
        }
    });
    let records = db.load().unwrap().automations;
    assert_eq!(records.len(), 9);
    assert!(records.contains_key(&id));
    assert_eq!(
        records.keys().copied().collect::<Vec<_>>(),
        reg.load()
            .unwrap()
            .workspaces
            .keys()
            .copied()
            .collect::<Vec<_>>()
    );
}

fn entry(n: u128) -> Entry {
    Entry {
        number: 0,
        run_id: Uuid::from_u128(n),
        attempt: 1,
        transition: "started".into(),
        at_ms: n as i64,
        slot: None,
        outcome: None,
        sessions: vec![],
        extra: Extra::new(),
    }
}

#[test]
fn history_recovers_torn_suffix_and_deduplicates_by_run_attempt_and_transition() {
    let (_dir, reg, id) = fixture();
    let db = reg.automations();
    let history = db.history(id);
    let mut row = entry(1);
    assert!(history.append(&row).unwrap());
    row.number = 1;
    let path = db
        .path()
        .parent()
        .unwrap()
        .join(id.to_string())
        .join("runs.jsonl");
    use std::io::Write;
    fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"{\"run_id\":")
        .unwrap();
    assert_eq!(history.entries().unwrap(), [row.clone()]);
    row.at_ms += 5;
    assert!(!history.append(&row).unwrap());
    row.transition = "failed".into();
    assert!(history.append(&row).unwrap());
    row.attempt = 2;
    assert!(history.append(&row).unwrap());
    assert_eq!(history.entries().unwrap().len(), 3);
    fs::write(&path, b"bad\n").unwrap();
    assert!(history.append(&row).is_err());
    assert_eq!(fs::read(path).unwrap(), b"bad\n");
}

#[test]
fn compaction_counts_runs_and_preserves_unresolved_and_live_transcript_links() {
    let (_dir, reg, id) = fixture();
    let db = reg.automations();
    let history = db.history(id);
    history.append(&entry(0)).unwrap();
    let path = db
        .path()
        .parent()
        .unwrap()
        .join(id.to_string())
        .join("runs.jsonl");
    let mut bytes = Vec::new();
    for i in 0..2004 {
        let mut row = entry(i);
        if i == 1 || i == 2 {
            row.sessions.push(SessionLink {
                canonical_id: None,
                session: i.to_string(),
                attempt: 1,
                extra: Extra::new(),
            });
        }
        row.extra.insert("future".into(), json!(true));
        for event in ["started", "finished"] {
            row.transition = event.into();
            serde_json::to_writer(&mut bytes, &row).unwrap();
            bytes.push(b'\n');
        }
    }
    fs::write(path, bytes).unwrap();
    history
        .compact(&HashSet::from([Uuid::nil()]), |s| s == "1")
        .unwrap();
    let rows = history.entries().unwrap();
    assert_eq!(rows.len(), 4004);
    assert_eq!(rows[0].run_id, Uuid::nil());
    assert_eq!(rows[2].sessions[0].session, "1");
    assert_eq!(rows[4].run_id, Uuid::from_u128(4));
    assert_eq!(rows[4].extra["future"], true);
}

#[test]
fn runs_keep_their_numbers_through_retries_and_compaction() {
    let (_dir, reg, id) = fixture();
    let history = reg.automations().history(id);
    for (run, attempt) in [(1, 1), (2, 1), (1, 2), (3, 1)] {
        let row = Entry {
            attempt,
            ..entry(run)
        };
        history.append(&row).unwrap();
    }
    let numbers = || {
        let rows = history.entries().unwrap().into_iter();
        rows.map(|e| (e.run_id.as_u128(), e.number))
            .collect::<Vec<_>>()
    };
    assert_eq!(numbers(), [(1, 1), (2, 2), (1, 1), (3, 3)]);
    // A row written before runs were numbered takes the next number.
    let text = fs::read_to_string(history.path()).unwrap();
    let old = text.replacen("\"number\":3,", "", 1);
    assert_ne!(text, old);
    fs::write(history.path(), old).unwrap();
    assert_eq!(numbers()[3], (3, 3));
    history.compact(&HashSet::new(), |_| false).unwrap();
    history.append(&entry(4)).unwrap();
    assert_eq!(numbers()[4], (4, 4));
}

#[test]
fn an_enabled_automation_is_archived_only_with_its_pause() {
    use crate::registry::ArchiveOptions;
    let (_dir, reg, id) = fixture();
    let db = reg.automations();
    db.enable(id, 200).unwrap();
    let forced = ArchiveOptions {
        force: true,
        pause: false,
    };
    let lease = reg.lease_archive(id).unwrap();
    assert!(matches!(
        reg.archive_with(&lease, forced).unwrap(),
        ArchiveResult::Enabled
    ));
    assert!(db.load().unwrap().automations[&id].enabled);
    let paused = ArchiveOptions {
        force: false,
        pause: true,
    };
    assert!(matches!(
        reg.archive_with(&lease, paused).unwrap(),
        ArchiveResult::Archived(..)
    ));
    assert!(!db.load().unwrap().automations[&id].enabled);
}

#[test]
fn a_live_transcript_keeps_the_successful_retry_of_an_old_failed_attempt() {
    let (_dir, reg, id) = fixture();
    let history = reg.automations().history(id);
    let mut first = entry(1);
    first.transition = "settled".into();
    first.outcome = Some(Outcome::Failed);
    first.sessions.push(SessionLink {
        session: "launch".into(),
        canonical_id: Some("live".into()),
        attempt: 1,
        extra: Extra::new(),
    });
    let second = Entry {
        attempt: 2,
        outcome: Some(Outcome::Quiet),
        sessions: vec![],
        ..first.clone()
    };
    history.append(&first).unwrap();
    history.append(&second).unwrap();
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(history.path())
        .unwrap();
    use std::io::Write;
    for n in 2..=2001 {
        writeln!(file, "{}", json!(entry(n))).unwrap();
    }
    drop(file);
    history.compact(&HashSet::new(), |s| s == "live").unwrap();
    let rows = history.entries().unwrap();
    assert_eq!(
        rows.len(),
        2002,
        "retain whole runs when any attempt has a live transcript"
    );
    assert_eq!(rows[1].run_id, first.run_id);
    assert_eq!(
        (rows[1].attempt, rows[1].outcome),
        (2, Some(Outcome::Quiet))
    );
    assert_eq!(rows[0].number, rows[1].number);
}

#[test]
fn slots_that_never_ran_are_saved_with_the_mark_until_the_history_holds_them() {
    let (_dir, reg, id) = fixture();
    let db = reg.automations();
    let mut cfg = config();
    cfg.config.policy.missed = Missed::Skip;
    db.apply(id, cfg, 100).unwrap();
    db.enable(id, 100).unwrap();
    let state = || db.load().unwrap().automations[&id].clone();
    let slot = |at| Slot::new(id, state().generation, at, None);
    let run = Uuid::from_u128;
    let rows = |rows: &[Entry]| -> Vec<_> {
        rows.iter()
            .map(|e| (e.run_id, e.slot.as_ref().unwrap().at_ms, e.outcome.unwrap()))
            .collect()
    };
    // A pending run gives way to a newer slot, itself too late to run.
    db.claim(id, slot(200), run(1), 200).unwrap();
    db.claim(id, slot(300), run(2), 200_000).unwrap();
    let late = [
        (run(1), 200, Outcome::Missed),
        (run(2), 300, Outcome::Missed),
    ];
    assert_eq!((state().consumed, state().active), (Some(300), None));
    assert_eq!(rows(&state().unwritten), late);
    // One passes a run under way.
    db.claim_manual(id, run(3)).unwrap();
    db.transition(id, |r| r.active.as_mut().unwrap().start())
        .unwrap();
    db.claim(id, slot(200_100), run(4), 200_100).unwrap();
    let all = [late[0], late[1], (run(4), 200_100, Outcome::Skipped)];
    assert_eq!(rows(&state().unwritten), all);

    // The writer died between a row and the save that forgets it.
    let history = db.history(id);
    history.append(&state().unwritten[0]).unwrap();
    db.write_history(id).unwrap();
    assert_eq!(rows(&history.entries().unwrap()), all);
    assert!(state().unwritten.is_empty());

    // What cannot be written is not forgotten.
    db.claim(id, slot(200_200), run(5), 200_200).unwrap();
    let kept = fs::read(history.path()).unwrap();
    fs::write(history.path(), "not a row\n").unwrap();
    assert!(db.write_history(id).is_err());
    assert_eq!(state().unwritten.len(), 1);
    fs::write(history.path(), kept).unwrap();
    db.write_history(id).unwrap();
    assert_eq!(history.entries().unwrap().len(), 4);
}

#[test]
fn history_rekey_only_changes_matching_links_of_the_named_run_and_attempt() {
    use std::os::unix::fs::MetadataExt;
    let (_dir, reg, id) = fixture();
    let history = reg.automations().history(id);
    let link = |session: &str, attempt| SessionLink {
        session: session.into(),
        canonical_id: None,
        attempt,
        extra: Extra::new(),
    };
    for (run, attempt, transition) in [
        (1, 1, "started"),
        (1, 1, "settled"),
        (1, 2, "settled"),
        (2, 1, "settled"),
    ] {
        let mut row = entry(run);
        row.attempt = attempt;
        row.transition = transition.into();
        row.sessions = vec![link("minted", attempt), link("other", attempt)];
        row.extra.insert("future".into(), json!(true));
        history.append(&row).unwrap();
    }
    let run = Uuid::from_u128(1);
    let mut expected = history.entries().unwrap();
    assert!(history.rekey(run, 1, "minted", "provider").unwrap());
    assert!(history.rekey(run, 1, "provider", "canonical").unwrap());
    for row in &mut expected[..2] {
        row.sessions[0].canonical_id = Some("canonical".into());
    }
    assert_eq!(history.entries().unwrap(), expected);
    let inode = fs::metadata(history.path()).unwrap().ino();
    assert!(!history.rekey(run, 1, "minted", "canonical").unwrap());
    assert!(!history.rekey(run, 1, "missing", "canonical").unwrap());
    assert_eq!(
        fs::metadata(history.path()).unwrap().ino(),
        inode,
        "no-op rekeys must not replace the history"
    );
}
