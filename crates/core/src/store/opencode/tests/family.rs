//! Subagents: found below their session, opened under its address, and traced back to the call that spawned them.

use super::*;
use crate::session::reader::about::Kin;
use crate::session::reader::address::{self, Opened};
use crate::session::reader::{family::Family, stats, DocKind};
use crate::store::paths::Roots;

const TOP: &str = "ses_d43dce4bbffedzAu3d91CrMvpX";
const OUTER: &str = "ses_d43dce3a6ffeSW0vBdy2AU7nQA";
const INNER: &str = "ses_d43dce38bffeL2aWYYvmDHe0FW";

fn roots(store: &Store) -> Roots {
    Roots { opencode: Some(store.home.clone()), ..Roots::default() }
}

fn open(store: &Store, s: &str) -> Opened {
    address::open(&roots(store), s).unwrap_or_else(|e| panic!("{s}: {e:#}"))
}

fn refused(store: &Store, s: &str) -> String {
    format!("{:#}", address::open(&roots(store), s).unwrap_err())
}

#[test]
fn a_session_opens_by_id_prefix_or_path() {
    let store = Store::of(&["multi"]);
    let path = store.session(PROMPTED[0]).path();
    let given = path.display().to_string();
    for typed in [PROMPTED[0], &PROMPTED[0].to_ascii_uppercase(), "ses_d43dd33b", &given] {
        assert_eq!(paths::resolve_session(&roots(&store), typed).unwrap().0, path, "{typed}");
        let opened = open(&store, typed);
        assert_eq!((opened.doc.session_id.as_str(), opened.doc.turns.len()), (PROMPTED[0], 8), "{typed}");
        assert!(opened.family.is_none());
    }
    let archived = store.session(ARCHIVED).path().display().to_string();
    assert_eq!(open(&store, &archived).doc.session_id, ARCHIVED, "a path opens an archived one");
    assert!(refused(&store, ARCHIVED).contains("not found"), "but no list names it");
    let id_at = |path: &str| paths::resolve_session_id(&roots(&store), Vec::new(), path);
    assert_eq!((id_at(&given).unwrap(), id_at(&archived).unwrap()), (PROMPTED[0].to_string(), ARCHIVED.to_string()));
    let db = store.home.db.display();
    assert!(refused(&store, "ses_nothing").contains(&format!("no session id under {db} starts with it")));
    assert_eq!(refused(&store, &format!("{db}/ses_none")), format!("no session ses_none in {db}"));
    assert!(refused(&store, &format!("{given}/ses_child")).starts_with("no child 'ses_child': ses_d43dd33b has no subagents"));
    assert!(refused(&store, &db.to_string()).contains("OpenCode's <database>/<session id>"));
}

#[test]
fn a_subagent_opens_under_its_sessions_address_however_it_is_named() {
    let store = Store::of(&["subagents"]);
    let path = |id: &str| store.session(id).path().display().to_string();
    for (id, short) in [(OUTER, "ses_d43dce3a"), (INNER, "ses_d43dce38")] {
        let address = format!("ses_d43dce4b/{short}");
        for typed in [id, short, &id.to_ascii_uppercase(), &path(id), &address, &format!("{}/{short}", path(TOP)), &format!("{TOP}/{id}")] {
            let opened = open(&store, typed);
            assert_eq!((opened.name.as_str(), opened.doc.session_id.as_str()), (address.as_str(), id), "{typed}");
            assert_eq!(opened.doc.origin.kind, DocKind::Subagent);
        }
    }
    let error = paths::resolve_session_id(&roots(&store), Vec::new(), &path(OUTER)).unwrap_err().to_string();
    assert!(error.contains("is not a session's own file"), "{error}");
    assert_eq!(open(&store, &format!("{TOP}/{OUTER}/{INNER}")).doc.session_id, INNER);
    assert!(refused(&store, "ses_d43dce3").starts_with("'ses_d43dce3' matches 2 agents: "));
    assert!(refused(&store, &format!("{TOP}/{INNER}/{OUTER}")).starts_with("no child"));
}

#[test]
fn a_sessions_handle_runs_to_where_the_databases_sessions_differ() {
    let store = Store::of(&["subagents", "multi"]);
    let twin = "ses_d43dce4bzzzz";
    let rename = format!(
        "pragma foreign_keys = off; update session_v2 set id = '{twin}' where id = '{0}'; update session_message set session_id = '{twin}' where session_id = '{0}'",
        PROMPTED[1]
    );
    store.writer.execute_batch(&rename).unwrap();
    let outer = open(&store, OUTER);
    assert_eq!(outer.name, "ses_d43dce4bb/ses_d43dce3a");
    assert_eq!(open(&store, &outer.name).doc.session_id, OUTER);
}

#[test]
fn a_family_holds_every_subagent_below_and_the_call_that_spawned_each() {
    let store = Store::of(&["subagents"]);
    let doc = open(&store, TOP).doc;
    let family = Family::of(&doc);
    let children: Vec<_> = family.children.iter().map(|c| (c.id.as_str(), c.parent_agent.as_deref(), c.role.as_deref(), c.description.as_deref())).collect();
    assert_eq!(children, [(OUTER, None, Some("general"), Some("Outer task")), (INNER, Some(OUTER), Some("explore"), Some("Inner task"))]);
    let outer = open(&store, OUTER);
    let kin = Kin::new(&outer.doc, outer.family);
    assert_eq!(kin.spawn(&outer.doc).as_deref(), Some("#2.1"));
    let own: Vec<_> = kin.children().iter().map(|c| kin.family.addr(c)).collect();
    assert_eq!(own, ["ses_d43dce4b/ses_d43dce38"], "its own are beside it in the session's family");
    let ran = stats::of(&family.children[0].path).unwrap();
    assert_eq!((ran.calls, ran.total_tokens(), ran.ended), (1, Some(195), Some(true)));

    // A follow-up is the same call with the subagent's id in it, and does not spawn it again.
    let again = "insert into session_part select 'msg_2bc232fd4001636r5vc9olycHT', session_id, 1, type, call_id, time_created, time_updated, data
        from session_part where message_id = 'msg_2bc231c390019Pz5BBBuagnGIP' and ordinal = 1";
    store.writer.execute(again, []).unwrap();
    assert_eq!(descendants(&store.session(TOP)).unwrap()[0].call, family.children[0].tool_use_id);
}

#[test]
fn a_listed_session_is_stamped_with_every_subagent_below_it() {
    let store = Store::of(&["subagents", "multi"]);
    let listing = || listing(&store.home.db).unwrap();
    let one = |id: &str| listing().into_iter().find(|s| s.session.id == id).unwrap_or_else(|| panic!("{id} is not listed"));
    let mut named: Vec<String> = listing().into_iter().map(|s| s.session.id).collect();
    named.sort();
    let mut want = [PROMPTED[0], PROMPTED[1], TOP];
    want.sort();
    assert_eq!(named, want);
    let stamp = |id: &str| (id.to_owned(), store.session(id).stamp());
    let top = one(TOP);
    assert_eq!((top.session, top.created), (store.session(TOP), 1798452747094));
    assert_eq!(top.stamps, [stamp(INNER), stamp(OUTER), stamp(TOP)]);
    assert_eq!(one(PROMPTED[0]).stamps, [(PROMPTED[0].to_owned(), Some(59))]);
    store.writer.execute("update event_sequence set seq = seq + 1 where aggregate_id = ?1", [INNER]).unwrap();
    assert_ne!(one(TOP).stamps, top.stamps, "a subagent's work is read with its session");
    assert_eq!(super::listing(&store.home.data.join("none.db")).unwrap(), []);
    store.writer.execute_batch("drop table event_sequence").unwrap();
    assert!(super::listing(&store.home.db).is_err(), "one that can't be read is no empty one");
}

#[test]
fn the_top_of_a_chain_is_the_session_the_user_started() {
    let store = Store::of(&["subagents"]);
    let top = |id: &str| top_of(&store.session(id)).id;
    assert_eq!([top(INNER), top(OUTER), top(TOP), top("ses_none")], [TOP, TOP, TOP, "ses_none"]);
    // OpenCode deletes a session before its subagents, so a deletion cut short leaves them.
    store.writer.execute_batch(&format!("pragma foreign_keys = off; delete from session_v2 where id = '{TOP}'")).unwrap();
    assert_eq!(top(INNER), OUTER);
    store.writer.execute("update session_v2 set parent_id = ?1 where id = ?2", [INNER, OUTER]).unwrap();
    assert_eq!(descendants(&store.session(OUTER)).unwrap().len(), 1, "a loop ends");
    assert_eq!(top(INNER), OUTER);
}

#[test]
fn a_starting_service_runs_again_only_the_turns_recorded_as_unfinished() {
    let store = Store::of(&["quit_midturn", "running_tool", "whole"]);
    let busy = |id: &str| store.writer.query_row("select time_busy from session_v2 where id = ?1", [id], |r| r.get(0)).unwrap();
    let mut left: Vec<String> = ["Quit mid-text", "Quit mid-tool"].map(|title| store.titled(title).id).to_vec();
    let running = store.writer.query_row("select id from session_v2 where time_suspended is not null and title not like 'Quit%'", [], |r| r.get(0));
    left.push(running.unwrap());
    left.sort();
    let expected: Vec<(String, i64)> = left.into_iter().map(|id| { let at = busy(&id); (id, at) }).collect();
    assert_eq!(unfinished(&store.home.db).unwrap(), expected);
    assert_eq!(unfinished(Path::new("/nowhere/opencode.db")).unwrap(), [], "OpenCode never ran");
    std::fs::write(store.home.data.join("not.db"), "text").unwrap();
    assert!(unfinished(&store.home.data.join("not.db")).is_err());
}
