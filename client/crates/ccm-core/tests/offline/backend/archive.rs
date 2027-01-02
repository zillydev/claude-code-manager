//! Archiving through the backend: the mark and what goes with it (the idle host, the unread reply), the refusals, and the
//! poller taking the mark off once the session is at work or has a newer turn, whoever started it.

use ccm_core::Backend;
use ccm_core::persist::{MetaStore, ParentsStore};
use ccm_domain::archive::WORKING;
use ccm_domain::backend::chat::ChatEvent;
use ccm_domain::backend::meta::{MetaCommand, MetaDoc};
use ccm_domain::{Command, Event, Provider, SessionId, SessionState};

use super::{Rig, claude, failed};
use crate::store::{RICH, RICH_ID, append, line, text_reply, u, user, write_session};
use crate::{MAIN, ended, sid};

fn archive(rig: &Rig, sessions: &[&SessionId]) {
    let sessions = sessions.iter().map(|id| (*id).clone()).collect();
    rig.send(Command::Meta(MetaCommand::SetArchived { sessions, at_ms: Some(rig.backend.now_ms().unsigned_abs()) }));
}

fn meta(rig: &mut Rig, what: &str, done: impl Fn(&MetaDoc) -> bool) -> MetaDoc {
    match rig.until(what, |e| matches!(e, Event::Meta { doc, .. } if done(doc))) {
        Event::Meta { doc, .. } => doc,
        other => panic!("{other:?}"),
    }
}

fn mark(doc: &MetaDoc, id: &SessionId) -> Option<u64> {
    doc.sessions.get(id.as_str()).and_then(|m| m.archived_at_ms)
}

fn stored(rig: &Rig) -> MetaDoc {
    MetaStore::new(rig.dirs().config.join("session-meta.json")).load().unwrap().doc
}

/// Sessions on disk under `ids`, listed, with `edges` of who spawned whom.
fn listed(ids: &[String], trace: &'static str, edges: &[(&str, &str)]) -> Rig {
    let (ids, count) = (ids.to_vec(), ids.len());
    let mut rig = Rig::with(move |dirs, config| {
        config.claude_binary = Some(claude(dirs, trace, &[]));
        for id in &ids {
            write_session(&dirs.claude, "-work-app", id, &RICH.replace(RICH_ID, id));
        }
    });
    ParentsStore::new(rig.dirs().config.join("spawn-parents.json")).record_many(edges.iter().copied()).unwrap();
    rig.window(MAIN);
    rig.send(Command::LoadSessions);
    rig.sessions_until("the files", |rows| rows.len() == count);
    rig
}

#[test]
fn archiving_marks_the_session_read_and_a_newer_turn_brings_it_back_but_a_rename_does_not() {
    let one = sid(&u(1));
    let mut rig = listed(&[u(1)], "turn-reply", &[]);
    archive(&rig, &[&one]);
    let at = mark(&meta(&mut rig, "the mark", |doc| mark(doc, &one).is_some()), &one).unwrap();
    assert!(rig.backend.viewed().contains_key(&one), "its replies are read");

    let file = rig.dirs().claude.join(format!("projects/-work-app/{one}.jsonl"));
    append(&file, &format!("{}\n", serde_json::json!({ "type": "custom-title", "customTitle": "Renamed", "sessionId": one.as_str() })));
    rig.backend.poll_now();
    rig.sessions_until("the new name", |rows| rows.iter().any(|r| r.title == "Renamed"));
    assert_eq!(mark(&stored(&rig), &one), Some(at), "a rename moves only the file's own time");

    let second = at / 1000 + 5;
    let stamp = |text: String| {
        let when = chrono::DateTime::from_timestamp(second as i64, 0).unwrap().format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let mut v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        v["timestamp"] = when.into();
        format!("{v}\n")
    };
    append(
        &file,
        &(stamp(line(user("again"), one.as_str(), 90, None, 1)) + &stamp(line(text_reply("m9", "back"), one.as_str(), 91, Some(90), 2))),
    );
    rig.backend.poll_now();
    meta(&mut rig, "the mark gone", |doc| mark(doc, &one).is_none());
    assert_eq!(mark(&stored(&rig), &one), None);
}

#[test]
fn an_idle_host_ends_with_the_archive_and_the_session_answers_again_after() {
    let mut rig = Rig::new();
    rig.window(MAIN);
    let s = rig.new_session(Provider::Claude);
    rig.prompt(&s, "hello");
    rig.chat_until(&s, "the turn's end", ended);
    rig.host_state(&s, SessionState::Idle);
    archive(&rig, &[&s]);
    meta(&mut rig, "the mark", |doc| mark(doc, &s).is_some());
    rig.chat_until(&s, "the host's end", |e| matches!(e, ChatEvent::Exit { exit } if exit.closed));
    rig.prompt(&s, "more");
    meta(&mut rig, "the mark gone as it runs", |doc| mark(doc, &s).is_none());
}

#[test]
fn a_session_at_work_and_the_owner_of_a_worker_at_work_are_refused_and_the_rest_archived() {
    let [owner, rest, worker] = [1, 2, 3].map(|n| sid(&u(n)));
    let mut rig = listed(&[u(1), u(2), u(3)], "turn-interrupt-text", &[(&u(3), &u(1))]);
    let busy = rig.new_session(Provider::Claude);
    ParentsStore::new(rig.dirs().config.join("spawn-parents.json")).record(busy.as_str(), owner.as_str()).unwrap();
    rig.prompt(&busy, "sleep");
    rig.chat_until(&busy, "half a reply", |e| matches!(e, ChatEvent::Delta { .. }));
    rig.backend.poll_now();
    archive(&rig, &[&busy, &owner, &worker, &rest]);
    let doc = meta(&mut rig, "the answer", |doc| mark(doc, &rest).is_some());
    for held in [&busy, &owner, &worker] {
        assert_eq!(mark(&doc, held), None, "{held}");
    }
    let Event::Failed { error, .. } = rig.until("why", |e| failed(e, "archive")) else { panic!() };
    assert_eq!(error.matches(WORKING).count(), 2, "itself and its owner, though no list holds it yet: {error}");
    assert!(error.contains(&format!("it is a worker of {owner} and hides with it")), "{error}");
}

#[test]
fn a_fork_of_an_archived_session_is_not_archived() {
    let one = sid(&u(1));
    let mut rig = listed(&[u(1)], "turn-reply", &[]);
    archive(&rig, &[&one]);
    meta(&mut rig, "the mark", |doc| mark(doc, &one).is_some());
    rig.send(Command::Fork { session: one, at_message: u(5), ask: 1 });
    let Event::Forked { made: Ok(fork), .. } = rig.until("the fork", |e| matches!(e, Event::Forked { .. })) else { panic!() };
    assert_eq!(mark(&stored(&rig), &fork), None);
}

#[test]
fn a_find_for_archived_sessions_looks_in_them_and_their_workers_alone() {
    let [owner, worker, other] = [1, 2, 3].map(|n| sid(&u(n)));
    let mut rig = listed(&[u(1), u(2), u(3)], "turn-reply", &[(&u(2), &u(1))]);
    archive(&rig, &[&owner]);
    meta(&mut rig, "the mark", |doc| mark(doc, &owner).is_some());
    let mut found = |query: &str| {
        rig.send(Command::GlobalFind { query: query.into(), page: 0 });
        let Event::FindResults(page) = rig.until("the hits", |e| matches!(e, Event::FindResults(_))) else { panic!() };
        let mut ids: Vec<SessionId> = page.hits.into_iter().map(|h| h.session).collect();
        ids.sort();
        ids.dedup();
        ids
    };
    assert_eq!(found("run the tests"), [owner.clone(), worker.clone(), other], "a plain find leaves none out");
    assert_eq!(found("is:archived run the tests"), [owner, worker]);
}
