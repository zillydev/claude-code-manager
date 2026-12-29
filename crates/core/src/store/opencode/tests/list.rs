//! Discovery, the change signature, the activity probe and the watcher.

use std::collections::HashSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::super::discover::discover;
use super::*;
use crate::session::reader::Doc;
use crate::session::render::RenderedTurn;
use crate::session::summary::{truncate_title, SessionSummary};
use crate::store::paths::Roots;
use crate::store::{dir_signature, scan_activity, External, Generating};

fn found(store: &Store) -> Vec<SessionSummary> {
    let found = discover(&store.home).unwrap();
    assert_eq!(found.warnings, Vec::<String>::new());
    found.sessions
}

fn roots(home: &Home) -> Roots {
    Roots { opencode: Some(home.clone()), ..Roots::default() }
}

fn row(store: &Store, id: &str) -> SessionSummary {
    found(store).into_iter().find(|s| s.id == id).unwrap_or_else(|| panic!("{id} is not listed"))
}

fn at(ms: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms)
}

#[test]
fn a_row_says_what_the_database_does() {
    let store = Store::of(&["multi"]);
    let s = row(&store, PROMPTED[0]);
    assert_eq!((s.title.as_str(), s.has_generated_title, s.latest_prompt.as_deref()), ("Stub title", true, Some("Only plan")));
    assert_eq!((s.cwd.as_deref(), s.project_label.as_str(), s.git_branch), (Some("/Users/dev/project"), "project", None));
    assert_eq!((s.model.as_deref(), s.effort, s.total_tokens), (Some("stub/n"), None, 320));
    assert_eq!((s.mtime, s.last_event_at, s.awaiting_input), (at(1798452727413), Some(at(1798452727413)), true));
    assert_eq!((s.file_path, s.provider), (store.session(PROMPTED[0]).path(), Provider::OpenCode));
    assert_eq!((s.forked_from, s.forked_from_message, s.fork_boundary, s.fork_label), (None, None, None, None));
    store.writer.execute("update session_v2 set title = null where id = ?1", [PROMPTED[0]]).unwrap();
    let unnamed = row(&store, PROMPTED[0]);
    assert_eq!((unnamed.title.as_str(), unnamed.has_generated_title), ("Only plan", false));
}

/// A switch writes no message, so nothing in the conversation says that the next reply runs on another model.
#[test]
fn a_session_switched_since_its_last_reply_lists_what_it_runs_on_next() {
    let store = Store::of(&["multi"]);
    let ran = Some("stub/n");
    for (model, listed) in [
        (r#"{"id":"wide","providerID":"stub","variant":"max"}"#, (Some("stub/wide"), Some("max"))),
        (r#"{"id":"wide","providerID":"stub","variant":"default"}"#, (Some("stub/wide"), None)),
        ("no model", (ran, None)),
    ] {
        store.writer.execute("update session_v2 set model = ?1 where id = ?2", [model, PROMPTED[0]]).unwrap();
        let s = row(&store, PROMPTED[0]);
        assert_eq!((s.model.as_deref(), s.effort.as_deref()), listed);
    }
}

/// The list reads a few rows of each session and the transcript all of them, so each checks the other.
#[test]
fn a_row_agrees_with_the_transcript_it_opens() {
    let mut checked = 0;
    for fixture in FIXTURES {
        let store = Store::of(&[fixture]);
        let tools = discover(&store.home).unwrap().tools;
        let mut called = HashMap::new();
        for s in found(&store) {
            let at = format!("{fixture}: {}", s.id);
            let r = opened(&store.session(&s.id), Generating::Draw);
            assert_eq!(s.title, truncate_title(r.title), "{at}");
            assert_eq!(s.latest_prompt, r.latest_prompt.map(truncate_title), "{at}");
            assert_eq!(s.total_tokens, r.stats.context_tokens, "{at}");
            assert_eq!(s.cwd, r.stats.cwd, "{at}");
            let ran = r.turns.iter().rev().find_map(|t| match t {
                RenderedTurn::Assistant { model, effort, .. } => Some((model.clone(), effort.clone())),
                _ => None,
            });
            if let Some(ran) = ran {
                assert_eq!((s.model, s.effort), ran, "{at}");
            }
            let copied = copied(&store, &s.id);
            let last = r.turns.iter().rposition(|t| t.uuids().iter().any(|u| copied.contains(u)));
            let boundary = s.fork_boundary.map(|id| r.turns.iter().position(|t| t.uuids().contains(&id)));
            assert_eq!(boundary, last.map(Some), "{at}: the boundary is the last copied turn");
            if s.forked_from.is_none() {
                for call in Doc::open(&s.file_path).unwrap().model_calls() {
                    *called.entry(call.name.clone()).or_insert(0) += 1;
                }
            }
            checked += 1;
        }
        if fixture != "fork" {
            assert_eq!(tools, called, "{fixture}");
        }
    }
    assert_eq!(checked, 77);
}

/// The ids the transcript gives what session `id` copied from its parent.
fn copied(store: &Store, id: &str) -> HashSet<String> {
    let mut stored = store.writer.prepare(&format!("select m.id from session_message m where m.session_id = ?1 and {}", db::COPIED)).unwrap();
    let ids = stored.query_map([id], |r| r.get::<_, String>(0)).unwrap();
    ids.map(|id| ids::message_uuid(&id.unwrap()).to_string()).collect()
}

#[test]
fn a_fork_names_its_parent_and_where_it_left_it() {
    let store = Store::of(&["fork"]);
    let parent = store.session("ses_d43dcf06fffeKdQBEn15I5hbeq");
    let text_at = |session: &Locator, uuid: Option<&String>| {
        let turns = opened(session, Generating::Draw).turns;
        let turn = turns.into_iter().find(|t| t.uuids().iter().any(|u| Some(u) == uuid));
        turn.map(|t| t.timestamp())
    };
    let before = row(&store, "ses_d43dcebfafferX98Pb2nC0s3cR");
    assert_eq!(before.forked_from.as_ref(), Some(&parent.id));
    assert_eq!((before.title.as_str(), before.fork_label.as_deref()), ("Stub title (fork #1)", Some("In the fork")));
    let left = text_at(&parent, before.forked_from_message.as_ref());
    assert!(left.is_some());
    assert_eq!(text_at(&store.session(&before.id), before.fork_boundary.as_ref()), left, "one turn, in each under its own id");
    let reply = ids::message_uuid("msg_2bc231405002CD6SZHetEZJfO3_27").to_string();
    assert_eq!(before.fork_boundary.as_ref(), Some(&reply), "its last copied reply, not the message ending the turn, which draws nothing");
    let whole = row(&store, "ses_d43dcebf6ffe1Up0iNdUgHhfWw");
    assert_eq!(whole.fork_label.as_deref(), Some("Stub title (fork #1)"), "nothing was typed in it yet");
    let of_a_fork = row(&store, "ses_d43dce974ffeR1lUUqbUIYRxJX");
    assert_eq!((of_a_fork.forked_from, of_a_fork.fork_label.as_deref()), (Some(before.id.clone()), Some("Deeper")));
    assert_eq!(discover(&store.home).unwrap().tools, HashMap::from([("shell".to_owned(), 1)]), "each copy of the call is the parent's");
    let cuts = Store::of(&["fork_cuts"]);
    for title in ["Stopped", "Compacted last", "Told last"] {
        let (parent, fork) = (cuts.titled(title), row(&cuts, &cuts.titled(&format!("{title} (fork #1)")).id));
        let left = text_at(&parent, fork.forked_from_message.as_ref());
        assert!(left.is_some(), "{title}");
        assert_eq!(text_at(&cuts.session(&fork.id), fork.fork_boundary.as_ref()), left, "{title}");
    }
    store.writer.execute("delete from session_message where session_id = ?1", [&parent.id]).unwrap();
    store.writer.execute("update event_sequence set seq = seq + 1", []).unwrap();
    let orphan = row(&store, &before.id);
    assert_eq!((orphan.forked_from_message, orphan.fork_boundary), (None, before.fork_boundary));
}

#[test]
fn a_session_is_read_again_only_once_it_changed() {
    let store = Store::of(&["multi"]);
    let prompts = |store: &Store| PROMPTED.map(|id| row(store, id).latest_prompt.unwrap());
    let [first, second] = prompts(&store);
    // Without a new number the change can't have come from OpenCode, so only a second read would show it.
    store.writer.execute("update session_message set data = json_set(data, '$.text', 'new') where type = 'user'", []).unwrap();
    assert_eq!(prompts(&store), [first, second.clone()]);
    store.writer.execute("update event_sequence set seq = seq + 1 where aggregate_id = ?1", [PROMPTED[0]]).unwrap();
    assert_eq!(prompts(&store), ["new".to_owned(), second]);
}

#[test]
fn the_signature_moves_with_what_a_row_shows_and_nothing_else() {
    let store = Store::of(&["multi", "subagents"]);
    let mut last = dir_signature(&roots(&store.home));
    let mut moves = |sql: &str| {
        store.writer.execute_batch(sql).unwrap();
        let now = dir_signature(&roots(&store.home));
        std::mem::replace(&mut last, now) != now
    };
    assert!(!moves(""));
    let step = |id: &str| format!("update event_sequence set seq = seq + 1 where aggregate_id = '{id}'");
    assert!(moves(&step(PROMPTED[1])), "a turn's end moves nothing else");
    assert!(moves(&format!("update session_v2 set title = 'Renamed' where id = '{}'", PROMPTED[1])));
    assert!(moves(&format!("update session_v2 set time_archived = 1 where id = '{}'", PROMPTED[1])));
    assert!(!moves(&step(ARCHIVED)));
    assert!(!moves(&step("ses_d43dce38bffeL2aWYYvmDHe0FW")), "a subagent's work is not its session's");
    assert!(!moves("insert into kv values ('k', '1', 0, 0)"));
}

#[test]
fn a_database_not_made_yet_holds_no_sessions() {
    let store = Store::of(&[]);
    let home = Home { db: store.home.data.join("none.db"), ..store.home.clone() };
    let none = store::discover(&roots(&home), &store::DiscoverCache::in_memory()).unwrap();
    assert!(none.sessions.is_empty() && none.warnings.is_empty());
    assert!(scan_activity(&roots(&home), 60).is_empty());
    assert!(!home.db.exists());
}

#[test]
fn a_session_that_cannot_be_read_is_a_warning_beside_the_others() {
    let store = Store::of(&["multi"]);
    store.writer.execute("update session_message set data = '{' where session_id = ?1", [PROMPTED[0]]).unwrap();
    let found = discover(&store.home).unwrap();
    assert_eq!(found.sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), [PROMPTED[1]]);
    assert_eq!(found.warnings.len(), 1);
    assert!(found.warnings[0].starts_with(&store.session(PROMPTED[0]).path().display().to_string()), "{:?}", found.warnings);
}

#[test]
fn an_open_turn_runs_only_while_the_service_lives() {
    let store = Store::of(&["running_tool"]);
    let id = store.titled("Stopped mid-tool").id;
    let roots = roots(&store.home);
    let scan = |secs| scan_activity(&roots, secs).into_iter().map(|a| (a.id, a.last_event_at, a.awaiting_input, a.external)).collect::<Vec<_>>();
    // The tool's part is the newest thing stored; the message it belongs to and the prompt are older.
    let last = Some(at(1798452740844));
    assert_eq!(scan(0), [(id.clone(), last, false, None)], "paused until a service resumes it, and every other session is old");
    store.serve();
    assert_eq!(scan(0), [(id.clone(), last, false, Some(External::Running))]);
    let all = scan(u64::MAX);
    assert_eq!(all.len(), 7);
    assert!(all.iter().filter(|a| a.0 != id).all(|a| a.2 && a.3.is_none()), "a finished turn waits for the user: {all:?}");
}

#[test]
fn a_later_turn_runs_though_an_earlier_one_ended() {
    let store = Store::of(&["running_text"]);
    let id = store.titled("Stopped mid-text").id;
    let samples = scan_activity(&roots(&store.home), 0);
    assert_eq!(samples.iter().map(|a| (&a.id, a.last_event_at, a.awaiting_input)).collect::<Vec<_>>(), [(&id, Some(at(1798452739287)), false)], "the last thing it stored");
    assert!(!row(&store, &id).awaiting_input);
}

#[test]
fn a_service_is_the_live_process_that_wrote_the_state_file() {
    let store = Store::of(&[]);
    let file = store.home.state.join("service.json");
    let known = || registered(&store.home).unwrap().map(|s| (s.id, s.url, s.password, s.version));
    assert!(known().is_none(), "no file");
    store.serve();
    let text = |s: &str| Some(s.to_owned());
    assert!(known() == Some(("one".into(), "http://127.0.0.1:1".into(), text("p"), text("2.6.7"))));
    let mut ended = std::process::Command::new("/usr/bin/true").spawn().unwrap();
    ended.wait().unwrap();
    let state = |pid: i64| std::fs::write(&file, format!(r#"{{"url":"http://127.0.0.1:1","pid":{pid}}}"#)).unwrap();
    state(i64::from(std::process::id()));
    assert!(known() == Some((String::new(), "http://127.0.0.1:1".into(), None, None)), "OpenCode requires no more than these");
    for pid in [i64::from(ended.id()), 0, -1] {
        state(pid);
        assert!(known().is_none(), "{pid}");
    }
    store.serve();
    let before = SystemTime::now() - Duration::from_secs(3600 * 24 * 365);
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(before).unwrap();
    assert!(known().is_none(), "the pid is another program's by now");
    std::fs::write(&file, r#"{"url":"ht"#).unwrap();
    assert!(known().is_none(), "half written");
}

#[test]
fn only_a_change_to_its_own_session_wakes_a_window() {
    let store = Store::of(&["multi"]);
    let (tx, rx) = std::sync::mpsc::channel();
    let watcher = store::watcher::watch_opencode_session(&store.session(PROMPTED[0]).path(), tx).unwrap();
    let step = |id: &str| store.writer.execute("update event_sequence set seq = seq + 1 where aggregate_id = ?1", [id]).unwrap();
    step(PROMPTED[1]);
    assert!(rx.recv_timeout(store::watcher::WAL_POLL * 4).is_err(), "another session's turn");
    for _ in 0..2 {
        step(PROMPTED[0]);
        rx.recv_timeout(Duration::from_secs(10)).expect("its own change woke nothing");
    }
    drop(watcher);
    while rx.recv().is_ok() {}
    let (tx, _rx) = std::sync::mpsc::channel();
    assert!(store::watcher::watch_opencode_session(&store.home.db, tx).is_err(), "a database alone names no session");
}
