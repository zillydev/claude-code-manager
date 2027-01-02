//! `ccm session archive` and `unarchive` through the socket: what the daemon stores, tells open windows and ends, and what it
//! refuses whole.

use ccm_core::Backend;
use ccm_core::persist::{ConfigDir, MetaStore, ParentsStore};
use ccm_domain::archive::WORKING;
use ccm_domain::backend::meta::{MetaCommand, MetaDoc};
use ccm_domain::session::{Provider, SessionId};
use ccm_domain::{Command, Event};
use claude_code_manager_orch::protocol::{Request, Response, State};

use crate::attach::Ui;
use crate::fork::{SOURCE, claude, row};
use crate::{Rig, send};

fn archive(sessions: &[&str], archived: bool) -> Request {
    Request::Archive {
        sessions: sessions.iter().map(|s| (*s).to_owned()).collect(),
        archived,
    }
}

const OTHER: &str = "bbccccdd-0000-4000-8000-000000000002";

/// Session `id` on disk at rest: two finished turns.
fn settled(rig: &Rig, id: &str) -> std::path::PathBuf {
    let file = claude(&rig.cfg, &rig.work(), id);
    let text = std::fs::read_to_string(&file).unwrap();
    let turns: Vec<&str> = text.lines().take(4).collect();
    std::fs::write(&file, turns.join("\n") + "\n").unwrap();
    file
}

/// A prompt typed in a terminal and not answered yet lands in `file`, which the daemon has not polled since.
fn prompted(file: &std::path::Path) {
    let text = std::fs::read_to_string(file).unwrap();
    let mut line: serde_json::Value = serde_json::from_str(text.lines().nth(2).unwrap()).unwrap();
    line["parentUuid"] = "00000004-0000-4000-8000-000000000000".into();
    line["uuid"] = "00000005-0000-4000-8000-000000000000".into();
    line["timestamp"] = "2026-12-30T10:05:00Z".into();
    std::fs::write(file, format!("{text}{line}\n")).unwrap();
}

/// Has the daemon list every session on disk, none archived after.
fn known(rig: &Rig) {
    for archived in [true, false] {
        let done = rig.one(archive(&[OTHER], archived));
        assert!(matches!(done, Response::Archived { .. }), "{done:?}");
    }
}

fn mark(rig: &Rig, session: &str) -> Option<u64> {
    let meta = MetaStore::new(ConfigDir::new(&rig.cfg.config_dir).meta_json());
    let doc = meta.load().unwrap().doc;
    doc.sessions.get(session).and_then(|m| m.archived_at_ms)
}

fn refused(rig: &Rig, sessions: &[&str]) -> String {
    match rig.one(archive(sessions, true)) {
        Response::Error { message, code: 1 } => message,
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn a_cold_session_is_archived_by_a_prefix_and_brought_back_without_being_listed() {
    let rig = Rig::start();
    settled(&rig, SOURCE);
    let done = |archived| Response::Archived {
        sessions: vec![SOURCE.into()],
        archived,
    };
    assert_eq!(
        rig.one(archive(&[&SOURCE[..12], SOURCE], true)),
        done(true),
        "named twice, answered once"
    );
    assert!(mark(&rig, SOURCE).is_some());
    assert!(row(&rig, SOURCE).is_none(), "`ls` learns of no new session");
    assert_eq!(rig.one(archive(&[SOURCE], false)), done(false));
    assert_eq!(mark(&rig, SOURCE), None);
}

#[test]
fn an_idle_host_ends_windows_hear_of_it_and_a_send_brings_the_session_back() {
    let rig = Rig::start();
    let (session, host) = rig.spawn(Provider::Claude, None);
    host.turn_ended("done");
    rig.sync();
    let mut ui = Ui::open(&rig, None);
    let marked = |doc: &MetaDoc| {
        let own = doc.sessions.get(&session);
        own.is_some_and(|m| m.archived_at_ms.is_some())
    };
    assert!(matches!(
        rig.one(archive(&[&session], true)),
        Response::Archived { archived: true, .. }
    ));
    let told = ui.until(|e| matches!(e, Event::Meta { doc, .. } if marked(doc)));
    let Event::Meta { rev: at, .. } = told else {
        panic!("{told:?}")
    };
    host.await_closed();
    rig.sync();
    assert_eq!(row(&rig, &session).unwrap().state, State::Cold);

    rig.one(send(&session, "go on", false));
    ui.until(|e| matches!(e, Event::Meta { rev, doc } if *rev > at && !marked(doc)));
    assert_eq!(mark(&rig, &session), None);
}

#[test]
fn a_session_at_work_or_over_a_worker_at_work_refuses_the_whole_request() {
    let rig = Rig::start();
    settled(&rig, SOURCE);
    let (worker, host) = rig.spawn(Provider::Claude, Some(SOURCE));
    for held in [worker.as_str(), SOURCE] {
        let why = refused(&rig, &[held]);
        assert!(why.contains(held) && why.contains(WORKING), "{why}");
    }
    host.turn_ended("done");
    rig.sync();
    let (busy, _host) = rig.spawn(Provider::Claude, None);
    let why = refused(&rig, &[SOURCE, &busy]);
    assert!(why.contains(&busy) && !why.contains(SOURCE), "{why}");
    assert_eq!(mark(&rig, SOURCE), None, "nothing is archived beside it");
    assert!(refused(&rig, &["no-such-session"]).contains("no-such-session"));
}

#[test]
fn a_prompt_written_since_the_last_poll_refuses_the_whole_request() {
    let rig = Rig::start();
    settled(&rig, OTHER);
    let file = settled(&rig, SOURCE);
    known(&rig);
    prompted(&file);
    let why = refused(&rig, &[OTHER, SOURCE]);
    assert!(
        why.contains(SOURCE) && why.contains(WORKING) && !why.contains(OTHER),
        "{why}"
    );
    assert_eq!((mark(&rig, SOURCE), mark(&rig, OTHER)), (None, None));
}

#[test]
fn a_prompt_written_to_a_worker_since_the_last_poll_refuses_its_owner() {
    let rig = Rig::start();
    settled(&rig, SOURCE);
    let file = settled(&rig, OTHER);
    let parents = ParentsStore::new(ConfigDir::new(&rig.cfg.config_dir).spawn_parents_json());
    parents.record_many([(OTHER, SOURCE)]).unwrap();
    for archived in [true, false] {
        let done = rig.one(archive(&[SOURCE], archived));
        assert!(matches!(done, Response::Archived { .. }), "{done:?}");
    }
    prompted(&file);
    let why = refused(&rig, &[SOURCE]);
    assert!(why.contains(SOURCE) && why.contains(WORKING), "{why}");
    assert_eq!(mark(&rig, SOURCE), None);
}

/// The rig's clock stands at 1970's first moment: `SOURCE` and `OWNER` last turned an hour before it, `OTHER` and the
/// owner's worker an hour after.
#[test]
fn each_session_takes_its_own_mark_and_an_owners_covers_its_workers() {
    const OWNER: &str = "ccccccdd-0000-4000-8000-000000000003";
    const WORKER: &str = "ddccccdd-0000-4000-8000-000000000004";
    let rig = Rig::start();
    for (id, hour) in [
        (SOURCE, "1969-12-31T23:"),
        (OTHER, "1970-01-01T01:"),
        (OWNER, "1969-12-31T23:"),
        (WORKER, "1970-01-01T01:"),
    ] {
        let file = settled(&rig, id);
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text.replace("2026-12-30T10:", hour)).unwrap();
    }
    let parents = ParentsStore::new(ConfigDir::new(&rig.cfg.config_dir).spawn_parents_json());
    parents.record_many([(WORKER, OWNER)]).unwrap();
    let done = rig.one(archive(&[SOURCE, OTHER, OWNER], true));
    assert!(matches!(done, Response::Archived { .. }), "{done:?}");
    let ahead = Some(3_604_000);
    assert_eq!(mark(&rig, SOURCE), Some(0), "now, whatever it went with");
    assert_eq!((mark(&rig, OTHER), mark(&rig, OWNER)), (ahead, ahead));
}

#[test]
fn a_windows_archive_reaches_every_window_and_a_refusal_only_its_own() {
    let rig = Rig::start();
    settled(&rig, SOURCE);
    let (busy, _host) = rig.spawn(Provider::Claude, None);
    let (mut asks, mut other) = (Ui::open(&rig, None), Ui::open(&rig, None));
    let ids = [SOURCE, busy.as_str()].map(|id| SessionId::new(id).unwrap());
    asks.backend.send(Command::Meta(MetaCommand::SetArchived {
        sessions: ids.to_vec(),
        at_ms: Some(u64::MAX / 4),
    }));
    asks.until(
        |e| matches!(e, Event::Failed { what, error } if what == "archive" && error.contains(WORKING)),
    );
    for ui in [&mut asks, &mut other] {
        ui.until(|e| {
            matches!(e, Event::Meta { doc, .. }
                if doc.sessions.contains_key(SOURCE) && !doc.sessions.contains_key(&busy))
        });
    }
    other.backend.ping().unwrap();
    let leaked = |e: &Event| matches!(e, Event::Failed { what, .. } if what == "archive");
    assert!(
        !other
            .backend
            .drain_with_operations()
            .iter()
            .any(|(_, e)| leaked(e))
    );
}
