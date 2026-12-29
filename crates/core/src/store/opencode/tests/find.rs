//! Global find, previews and fork points.

use std::collections::HashSet;

use super::*;
use crate::session::render::RenderedTurn;
use crate::store::{message_previews, search_messages, Generating, MessageFilters, SearchFile};

fn search(session: &Locator, text: &str) -> Vec<(String, String)> {
    let file = SearchFile { path: session.path(), session_id: session.id.clone(), only_uuids: None };
    let filters = MessageFilters { text: text.into(), limit: 100, ..Default::default() };
    search_messages(&[file], &filters).0.into_iter().map(|h| (h.role, h.snippet)).collect()
}

#[test]
fn find_reads_what_a_session_says_in_any_case() {
    let store = Store::of(&["multi", "skills"]);
    let hit = |role: &str, text: &str| (role.to_owned(), text.to_owned());
    let session = store.session(PROMPTED[0]);
    assert_eq!(search(&session, "WHICH YEAR"), [hit("user", "Which year is it?")]);
    assert_eq!(search(&session, "printed"), [hit("assistant", "I will run it. It printed 2026.")]);
    assert_eq!(search(&session, "say hello again"), [], "that is the other session's");
    store.writer.execute("update session_message set data = replace(data, 'greet', 'wave') where type = 'skill'", []).unwrap();
    assert_eq!(search(&store.titled("Skills and commands"), "/wave"), [hit("user", "/wave")], "its row lacks the slash");
    let say = |text: &str| {
        let sql = "update session_message set data = json_set(data, '$.text', ?2) where session_id = ?1 and seq = 4";
        store.writer.execute(sql, [&session.id, text]).unwrap();
    };
    say("100% of \"Quoted\" Ünïcode a_b");
    for query in ["100%", "\"quoted\"", "ünïcode", "A_B"] {
        assert_eq!(search(&session, query).len(), 1, "{query}");
    }
    for query in ["1%0", "a%b", "axb"] {
        assert_eq!(search(&session, query), [], "{query}");
    }
}

#[test]
fn find_reads_the_compact_command_no_row_spells_out() {
    let store = Store::of(&["fork_cuts"]);
    let session = store.titled("Compacted last");
    for query in ["/compact", "compact", "/COMPACT", "compac", "/"] {
        assert_eq!(search(&session, query), [("user".to_owned(), "/compact".to_owned())], "{query}");
    }
    assert_eq!(search(&store.titled("Stopped"), "compact"), []);
}

#[test]
fn a_message_is_previewed_and_found_by_any_id_its_turn_covers() {
    let store = Store::of(&["multi"]);
    let session = store.session(PROMPTED[0]);
    let part = ids::part_uuid("msg_2bc22cdb2001NVLteuXj4eIguu", 1);
    let prompt = ids::message_uuid("msg_2bc22cc86001UnVJyq7YKqhXjH");
    let wanted = HashSet::from([part, prompt, uuid::Uuid::nil()]);
    let previews = message_previews(&session.path(), &wanted);
    assert_eq!(previews.len(), 2);
    assert_eq!((previews[&part].snippet.as_str(), previews[&prompt].snippet.as_str()), ("I will run it.", "Say hello"));
    let file = SearchFile { path: session.path(), session_id: session.id, only_uuids: Some(vec![part]) };
    let (hits, _) = search_messages(&[file], &MessageFilters { limit: 10, ..Default::default() });
    assert_eq!(hits.iter().map(|h| h.uuid).collect::<Vec<_>>(), [Some(part)]);
}

/// The recorded forks say what OpenCode was asked for: one before the third prompt, one of the whole session.
#[test]
fn a_fork_after_a_turn_is_cut_before_the_message_that_follows_its_end() {
    let store = Store::of(&["fork"]);
    let session = store.session("ses_d43dcf06fffeKdQBEn15I5hbeq");
    let turns = opened(&session, Generating::Draw).turns;
    let points: Vec<String> = turns
        .iter()
        .filter_map(|t| match t {
            RenderedTurn::Assistant { fork_uuid, .. } | RenderedTurn::User { fork_uuid, .. } => Some(fork_uuid.clone()),
            _ => None,
        })
        .filter(|point| !point.is_empty())
        .collect();
    assert_eq!(points.len(), 3, "every reply that ended its turn, and no prompt");
    let before = |point: &str| transcript::fork_before(&session, point).unwrap();
    assert_eq!(before(&points[1]).as_deref(), Some("msg_2bc231186001EFt3IUEe92zKe1"));
    assert_eq!(before(&points[2]), None);
    let boundary = |id: &str| store.writer.query_row("select fork_boundary from session_v2 where id = ?1", [id], |r| r.get::<_, String>(0)).unwrap();
    assert_eq!(boundary("ses_d43dcebfafferX98Pb2nC0s3cR"), r#"{"type":"before","messageID":"msg_2bc231186001EFt3IUEe92zKe1"}"#);
    assert!(boundary("ses_d43dcebf6ffe1Up0iNdUgHhfWw").starts_with(r#"{"type":"through""#));
    let unknown = transcript::fork_before(&session, turns[0].uuids()[0].as_str()).unwrap_err().to_string();
    assert!(unknown.starts_with(&format!("no turn of {} ends at ", session.id)), "{unknown}");
}
