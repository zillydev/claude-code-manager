//! The 3-way merge through the store: a stale window never reverts another's save, a current one is stored exactly,
//! tag lists and the registry merge per item and per field, blank text never reaches the file, and the one-session
//! shorthands edit the stored document.

use ccm_core::persist::{MetaStore, TAG_PALETTE, merged};
use ccm_domain::backend::meta::{MetaCommand, MetaDoc, SessionMeta, TagDef};

use super::meta::{alias, load, save, tag};
use super::temp;
use crate::sid;

fn tags_of(doc: &MetaDoc, id: &str, names: &[&str]) -> MetaDoc {
    let mut doc = doc.clone();
    doc.sessions.entry(id.to_owned()).or_default().tags = names.iter().map(|n| (*n).to_owned()).collect();
    doc
}

fn apply(store: &MetaStore, command: MetaCommand) -> MetaDoc {
    store.apply(command).unwrap_or_else(|e| panic!("apply: {e}")).doc
}

#[test]
fn a_stale_window_never_reverts_another_windows_save() {
    let dir = temp();
    let store = MetaStore::new(dir.path().join("session-meta.json"));
    let both = MetaDoc::default();
    save(&store, &both, alias(&both, "s1", "from a"));
    // b still holds the copy from before a's save reached it.
    let stored = save(&store, &both, tags_of(&both, "s2", &["wip"])).doc;
    assert_eq!(stored.sessions["s1"].alias.as_deref(), Some("from a"), "b's whole document wrote over a's alias");
    assert_eq!(stored.sessions["s2"].tags, ["wip"]);
    assert_eq!(load(&store).doc, stored);
}

#[test]
fn a_window_whose_copy_is_current_is_stored_exactly() {
    let dir = temp();
    let store = MetaStore::new(dir.path().join("session-meta.json"));
    let first = MetaDoc { tags: vec![tag("a", "#1", false), tag("b", "#2", false)], ..tags_of(&MetaDoc::default(), "s", &["a", "b"]) };
    let stored = save(&store, &MetaDoc::default(), first).doc;
    let mut reordered = stored.clone();
    reordered.tags.reverse();
    reordered.sessions.entry("s".to_owned()).or_default().tags.reverse();
    let stored = save(&store, &stored, reordered.clone()).doc;
    assert_eq!(stored, reordered);
    // Only a stale copy is checked against the store: a current one is written as sent, a tag it unregistered too.
    let mut unregistered = stored.clone();
    unregistered.tags.retain(|t| t.name != "a");
    assert_eq!(save(&store, &stored, unregistered.clone()).doc, unregistered);
}

#[test]
fn two_windows_adding_and_removing_tags_on_one_session_both_land() {
    let base = MetaDoc { tags: vec![tag("a", "#1", false), tag("b", "#2", false)], ..tags_of(&MetaDoc::default(), "s", &["a"]) };
    let added_b = tags_of(&base, "s", &["a", "b"]);
    let removed_a_added_c = MetaDoc { tags: [base.tags.clone(), vec![tag("c", "#3", false)]].concat(), ..tags_of(&base, "s", &["c"]) };
    let stored = merged(added_b, &base, removed_a_added_c);
    assert_eq!(stored.sessions["s"].tags, ["b", "c"]);
    assert_eq!(stored.tags.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
}

#[test]
fn alias_edits_from_two_windows_keep_the_newer_change_per_field() {
    let base = alias(&MetaDoc::default(), "s", "old");
    let current = alias(&base, "s", "from a");
    let mut next = base.clone();
    next.sessions.entry("s".to_owned()).or_default().note = Some("from b".to_owned());
    let stored = merged(current, &base, next);
    assert_eq!(stored.sessions["s"].alias.as_deref(), Some("from a"), "b left the alias alone");
    assert_eq!(stored.sessions["s"].note.as_deref(), Some("from b"));
}

#[test]
fn a_rename_and_a_delete_from_a_stale_window_keep_other_sessions_tags_registered() {
    let base = MetaDoc { tags: vec![tag("old", "#1", false), tag("gone", "#2", false)], ..tags_of(&MetaDoc::default(), "x", &["old"]) };
    // Window A renamed old → new everywhere and deleted gone; window B, unheard, tagged y with gone.
    let renamed = MetaDoc { tags: vec![tag("new", "#1", false)], ..tags_of(&MetaDoc::default(), "x", &["new"]) };
    let stored = merged(renamed, &base, tags_of(&base, "y", &["gone"]));
    assert_eq!(stored.sessions["x"].tags, ["new"]);
    assert_eq!(stored.sessions["y"].tags, ["gone"]);
    let names: Vec<&str> = stored.tags.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["new", "gone"], "the rename stuck and a tag a session holds stays registered");
}

#[test]
fn a_tag_a_stale_window_applies_stays_registered() {
    let t = tag("t", "#1", false);
    let both = MetaDoc { tags: vec![t.clone()], ..tags_of(&MetaDoc::default(), "x", &["t"]) };
    let stored = merged(MetaDoc::default(), &both, tags_of(&both, "s", &["t"]));
    assert_eq!(stored.sessions["s"].tags, ["t"]);
    assert_eq!(stored.tags, std::slice::from_ref(&t), "s holds a tag the registry lost");
    let stored = merged(tags_of(&both, "s", &["t"]), &both, MetaDoc::default());
    assert_eq!(stored.sessions["s"].tags, ["t"]);
    assert_eq!(stored.tags, [t]);
}

#[test]
fn two_windows_changing_different_fields_of_a_tag_both_land() {
    let with = |t: TagDef| MetaDoc { tags: vec![t], ..MetaDoc::default() };
    let stored = merged(with(tag("t", "#1", true)), &with(tag("t", "#1", false)), with(tag("t", "#2", false)));
    assert_eq!(stored.tags, [tag("t", "#2", true)], "the recolor undid the archive");
    let stored = merged(with(tag("t", "#2", false)), &with(tag("t", "#1", false)), with(tag("t", "#1", true)));
    assert_eq!(stored.tags, [tag("t", "#2", true)], "the archive undid the recolor");
}

#[test]
fn a_tag_another_window_registered_survives_a_stale_windows_save() {
    let base = MetaDoc { tags: vec![tag("a", "#1", false)], ..MetaDoc::default() };
    let current = MetaDoc { tags: vec![tag("a", "#1", false), tag("fresh", "#2", false)], ..MetaDoc::default() };
    let stored = merged(current, &base, alias(&base, "s", "named"));
    assert_eq!(stored.tags, [tag("a", "#1", false), tag("fresh", "#2", false)], "an unused tag another window added was lost");
}

#[test]
fn blank_text_and_empty_entries_never_reach_the_file() {
    let dir = temp();
    let store = MetaStore::new(dir.path().join("session-meta.json"));
    let mut next = MetaDoc::default();
    let blank = SessionMeta { alias: Some(" \t".to_owned()), note: Some("\n".to_owned()), ..SessionMeta::default() };
    next.sessions.insert("blank".to_owned(), blank);
    next.sessions.insert("empty".to_owned(), SessionMeta::default());
    let padded = SessionMeta { alias: Some(" padded ".to_owned()), note: Some(" ".to_owned()), ..SessionMeta::default() };
    next.sessions.insert("kept".to_owned(), padded);
    let stored = save(&store, &MetaDoc::default(), next).doc;
    assert_eq!(stored.sessions.keys().collect::<Vec<_>>(), ["kept"]);
    let want = SessionMeta { alias: Some(" padded ".to_owned()), ..SessionMeta::default() };
    assert_eq!(stored.sessions["kept"], want, "a typed alias is kept as typed");
    assert_eq!(load(&store).doc, stored);
}

#[test]
fn the_shorthands_edit_one_session_of_the_stored_document() {
    let dir = temp();
    let store = MetaStore::new(dir.path().join("session-meta.json"));
    let other = alias(&MetaDoc::default(), "other", "untouched");
    save(&store, &MetaDoc::default(), other);
    let s = sid("s");

    let doc = apply(&store, MetaCommand::SetAlias { session: s.clone(), alias: Some("  named  ".to_owned()) });
    assert_eq!(doc.sessions["s"].alias.as_deref(), Some("named"), "a typed alias is trimmed");
    assert_eq!(doc.sessions["other"].alias.as_deref(), Some("untouched"));
    let doc = apply(&store, MetaCommand::SetNote { session: s.clone(), note: Some("a note".to_owned()) });
    assert_eq!(doc.sessions["s"].note.as_deref(), Some("a note"));

    let tags = [" wip ", "bug", "wip", ""].map(str::to_owned).to_vec();
    let doc = apply(&store, MetaCommand::SetTags { session: s.clone(), tags });
    assert_eq!(doc.sessions["s"].tags, ["wip", "bug"]);
    assert_eq!(doc.tags, [tag("wip", TAG_PALETTE[0], false), tag("bug", TAG_PALETTE[1], false)], "new names registered");

    let toggle = || MetaCommand::ToggleBookmark { session: s.clone(), message: "u1".to_owned() };
    assert_eq!(apply(&store, toggle()).sessions["s"].bookmarks, ["u1"]);
    assert!(apply(&store, toggle()).sessions["s"].bookmarks.is_empty());

    apply(&store, MetaCommand::SetAlias { session: s.clone(), alias: Some("   ".to_owned()) });
    apply(&store, MetaCommand::SetNote { session: s.clone(), note: None });
    let doc = apply(&store, MetaCommand::SetTags { session: s, tags: Vec::new() });
    assert!(!doc.sessions.contains_key("s"), "an emptied entry is dropped");
    assert_eq!(doc.tags.len(), 2, "unused tags stay registered");
    assert_eq!(apply(&store, MetaCommand::Load), load(&store).doc);
}

#[test]
fn a_sessions_mode_is_its_own_survives_a_restart_and_a_stale_window_and_follows_a_rekey() {
    let dir = temp();
    let store = MetaStore::new(dir.path().join("session-meta.json"));
    let set = |id: &str, mode: Option<&str>| MetaCommand::SetMode { session: sid(id), mode: mode.map(str::to_owned) };
    let before = load(&store).doc;
    let doc = apply(&store, set("a", Some("inputs")));
    assert_eq!(doc.sessions["a"].mode.as_deref(), Some("inputs"));
    assert!(!doc.sessions.contains_key("b"), "another session keeps no mode of its own");
    assert_eq!(load(&MetaStore::new(store.path())).doc.sessions["a"].mode.as_deref(), Some("inputs"), "read back from disk");

    let stored = save(&store, &before, tags_of(&before, "b", &["wip"])).doc;
    assert_eq!(stored.sessions["a"].mode.as_deref(), Some("inputs"), "a stale window's save keeps a's mode");

    let doc = apply(&store, MetaCommand::Rekey { from: sid("a"), to: sid("a2") });
    assert_eq!(doc.sessions["a2"].mode.as_deref(), Some("inputs"));
    apply(&store, set("c", Some("everything")));
    let doc = apply(&store, MetaCommand::Rekey { from: sid("c"), to: sid("a2") });
    assert_eq!(doc.sessions["a2"].mode.as_deref(), Some("inputs"), "the new id's own mode wins");

    let doc = apply(&store, set("a2", None));
    assert!(!doc.sessions.contains_key("a2"), "a cleared mode leaves an empty entry, which is dropped");
}

#[test]
fn promotion_merges_independently_and_follows_either_side_of_a_rekey() {
    let dir = temp();
    let store = MetaStore::new(dir.path().join("session-meta.json"));
    let promote = |id, promoted| MetaCommand::SetPromoted { session: sid(id), promoted };
    let promoted = apply(&store, promote("mint", true));
    let empty = MetaDoc::default();
    let with_note = save(&store, &empty, alias(&empty, "mint", "name")).doc;
    assert!(with_note.sessions["mint"].promoted);
    assert!(!save(&store, &promoted, empty).doc.sessions["mint"].promoted);
    apply(&store, promote("mint", true));
    let moved = apply(&store, MetaCommand::Rekey { from: sid("mint"), to: sid("native") });
    assert!(!moved.sessions.contains_key("mint"));
    assert!(moved.sessions["native"].promoted);
    apply(&store, MetaCommand::SetNote { session: sid("another"), note: Some("kept".into()) });
    let combined = apply(&store, MetaCommand::Rekey { from: sid("another"), to: sid("native") });
    assert!(combined.sessions["native"].promoted);
    let returned = apply(&store, promote("native", false));
    assert!(!returned.sessions["native"].promoted);
    assert_eq!(returned.sessions["native"].alias.as_deref(), Some("name"));
    assert_eq!(returned.sessions["native"].note.as_deref(), Some("kept"));
}

#[test]
fn a_closed_question_stays_closed_beside_another_window_s_edit_and_after_a_rekey() {
    let dir = temp();
    let store = MetaStore::new(dir.path().join("session-meta.json"));
    let close = |id, ask: &str| MetaCommand::CloseAsk { session: sid(id), ask: ask.into() };
    apply(&store, close("a", "q1"));
    let empty = MetaDoc::default();
    save(&store, &empty, alias(&empty, "a", "name"));
    apply(&store, close("a", "q1"));
    apply(&store, close("b", "q2"));
    let doc = apply(&store, MetaCommand::Rekey { from: sid("a"), to: sid("b") });
    assert_eq!(doc.sessions["b"].closed_asks, ["q2", "q1"]);
}

#[test]
fn an_archive_mark_merges_moves_with_a_rename_and_goes_with_a_return_to_workers() {
    let dir = temp();
    let store = MetaStore::new(dir.path().join("session-meta.json"));
    let archive = |ids: &[&str], at_ms| MetaCommand::SetArchived { sessions: ids.iter().map(|id| sid(id)).collect(), at_ms };
    let empty = MetaDoc::default();
    let marked = apply(&store, archive(&["a", "b"], Some(7)));
    let named = save(&store, &empty, alias(&empty, "a", "name")).doc;
    assert_eq!((named.sessions["a"].archived_at_ms, named.sessions["b"].archived_at_ms), (Some(7), Some(7)), "a stale window keeps it");
    assert!(!save(&store, &marked, empty).doc.sessions.contains_key("b"), "one that saw the mark takes it off");

    apply(&store, archive(&["a"], Some(7)));
    let moved = apply(&store, MetaCommand::Rekey { from: sid("a"), to: sid("a2") });
    assert_eq!(moved.sessions["a2"].archived_at_ms, Some(7));
    apply(&store, archive(&["later"], Some(9)));
    let joined = apply(&store, MetaCommand::Rekey { from: sid("later"), to: sid("a2") });
    assert_eq!(joined.sessions["a2"].archived_at_ms, Some(9), "the later of two");

    let promote = |promoted| MetaCommand::SetPromoted { session: sid("a2"), promoted };
    assert_eq!(apply(&store, promote(true)).sessions["a2"].archived_at_ms, Some(9));
    assert_eq!(apply(&store, promote(false)).sessions["a2"].archived_at_ms, None);
    assert_eq!(apply(&store, promote(true)).sessions["a2"].archived_at_ms, None, "nor does it come back with the next Keep");
    apply(&store, archive(&["only"], Some(1)));
    assert!(!apply(&store, archive(&["only"], None)).sessions.contains_key("only"), "an entry left with nothing is dropped");
}

/// `crates/core` reads the file for the CLI with no reach into this crate, so the two are held to one spelling here.
#[test]
fn the_shared_reader_reads_the_marks_this_store_writes() {
    let dir = temp();
    let config = ccm_core::persist::ConfigDir::new(dir.path());
    let store = MetaStore::new(config.meta_json());
    apply(&store, MetaCommand::SetArchived { sessions: vec![sid("a")], at_ms: Some(1_800_000_000_000) });
    apply(&store, MetaCommand::SetPromoted { session: sid("w"), promoted: true });
    let path = claude_code_manager_core::store::paths::session_meta_json(dir.path());
    assert_eq!(path, config.meta_json());
    let marks = claude_code_manager_core::store::session_meta::load(&path);
    assert_eq!(marks.archived.into_iter().collect::<Vec<_>>(), [("a".to_owned(), 1_800_000_000_000)]);
    assert_eq!(marks.promoted.into_iter().collect::<Vec<_>>(), ["w"]);
}
