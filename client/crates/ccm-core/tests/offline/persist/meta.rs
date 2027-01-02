//! `session-meta.json` on disk: load creates a missing file, saves merge and raise the rev only on a change, a malformed
//! file heals from the window's copy, an unreadable one is never written over, writes never expose a torn file, and the
//! startup sweep removes stale temps and pending entries.

use std::path::Path;
use std::time::{Duration, SystemTime};

use ccm_core::persist::{MetaStore, Stored, tmp_path, write_via};
use ccm_domain::backend::meta::{MetaCommand, MetaDoc, SessionMeta, TagDef};

use super::{make_unreadable, make_unwritable, names_in, read, restore, restore_dir, temp, write};

pub(super) fn alias(doc: &MetaDoc, id: &str, alias: &str) -> MetaDoc {
    let mut doc = doc.clone();
    doc.sessions.entry(id.to_owned()).or_default().alias = Some(alias.to_owned());
    doc
}

pub(super) fn tag(name: &str, color: &str, archived: bool) -> TagDef {
    TagDef { name: name.to_owned(), color: color.to_owned(), archived }
}

pub(super) fn save(store: &MetaStore, base: &MetaDoc, next: MetaDoc) -> Stored {
    store.save(base, next).unwrap_or_else(|e| panic!("save: {e}"))
}

pub(super) fn load(store: &MetaStore) -> Stored {
    store.load().unwrap_or_else(|e| panic!("load: {e}"))
}

fn store_in(dir: &Path) -> MetaStore {
    MetaStore::new(dir.join("session-meta.json"))
}

#[test]
fn a_missing_file_is_created_and_a_save_round_trips() {
    let dir = temp();
    let store = store_in(dir.path());
    assert_eq!(load(&store).doc, MetaDoc::default());
    assert_eq!(names_in(dir.path()), ["session-meta.json"]);
    let mut doc = MetaDoc { tags: vec![tag("wip", "#e5534b", false)], ..MetaDoc::default() };
    let entry = SessionMeta {
        archived_at_ms: Some(1_800_000_000_000),
        promoted: true,
        alias: Some("auth refactor".to_owned()),
        tags: vec!["wip".to_owned()],
        note: Some("blocked on X".to_owned()),
        bookmarks: vec!["00000000-0000-0000-0000-0000000000b1".to_owned()],
        mode: Some("inputs".to_owned()),
        closed_asks: vec!["call_1".into()],
    };
    doc.sessions.insert("abc".to_owned(), entry);
    assert_eq!(save(&store, &MetaDoc::default(), doc.clone()).doc, doc);
    assert_eq!(load(&MetaStore::new(store.path())).doc, doc);
    assert_eq!(names_in(dir.path()), ["session-meta.json"], "no temp file is left");
}

#[test]
fn a_rekey_moves_a_sessions_meta_to_its_new_id_filling_in_what_that_one_lacks() {
    let dir = temp();
    let store = store_in(dir.path());
    let sid = |raw: &str| ccm_domain::SessionId::new(raw).unwrap_or_else(|e| panic!("{e}"));
    let apply = |command| store.apply(command).unwrap_or_else(|e| panic!("{e}")).doc;
    apply(MetaCommand::SetTags { session: sid("minted"), tags: vec!["bug".into()] });
    apply(MetaCommand::SetNote { session: sid("minted"), note: Some("from the start screen".into()) });
    let doc = apply(MetaCommand::Rekey { from: sid("minted"), to: sid("agys") });
    assert!(!doc.sessions.contains_key("minted"), "nothing stays under the old id");
    let moved = &doc.sessions["agys"];
    assert_eq!((moved.tags.as_slice(), moved.note.as_deref()), (&["bug".to_owned()][..], Some("from the start screen")));

    apply(MetaCommand::SetTags { session: sid("second"), tags: vec!["wip".into()] });
    apply(MetaCommand::SetNote { session: sid("agys"), note: Some("kept".into()) });
    let doc = apply(MetaCommand::Rekey { from: sid("second"), to: sid("agys") });
    let joined = &doc.sessions["agys"];
    assert_eq!((joined.tags.as_slice(), joined.note.as_deref()), (&["bug".to_owned(), "wip".to_owned()][..], Some("kept")));
    let unchanged = apply(MetaCommand::Rekey { from: sid("never-tagged"), to: sid("other") });
    assert_eq!(unchanged, doc, "a session with no meta moves nothing");
}

#[test]
fn partial_json_fills_defaults_and_empty_fields_are_not_written() {
    let dir = temp();
    let store = store_in(dir.path());
    write(store.path(), r##"{ "tags": [{"name":"wip","color":"#e5534b"}], "sessions": { "abc": { "bookmarks": ["u1"] } } }"##);
    let doc = load(&store).doc;
    assert_eq!((doc.version, doc.tags.clone()), (1, vec![tag("wip", "#e5534b", false)]));
    assert_eq!(doc.sessions["abc"].bookmarks, ["u1"]);
    let json = serde_json::to_string(&doc).unwrap_or_else(|e| panic!("{e}"));
    assert!(!json.contains("archived") && !json.contains("alias") && json.contains("bookmarks"), "{json}");
}

#[test]
fn the_rev_rises_only_when_the_file_changes_and_is_shared_by_stores_on_one_path() {
    let dir = temp();
    let (a, b) = (store_in(dir.path()), store_in(dir.path()));
    let start = load(&a).rev;
    let first = save(&a, &MetaDoc::default(), alias(&MetaDoc::default(), "s", "one"));
    assert_eq!(first.rev, start + 1);
    assert_eq!(save(&b, &first.doc, first.doc.clone()).rev, first.rev, "a save that changes nothing keeps the rev");
    assert_eq!(save(&b, &first.doc, alias(&first.doc, "s", "two")).rev, start + 2);
    assert_eq!(load(&a).rev, start + 2);
}

#[test]
fn a_save_onto_a_file_that_does_not_parse_keeps_the_windows_copy_and_the_file() {
    let dir = temp();
    let store = store_in(dir.path());
    let mut base = MetaDoc { tags: vec![tag("wip", "#1", false)], ..MetaDoc::default() };
    let kept = SessionMeta { alias: Some("kept".to_owned()), tags: vec!["wip".to_owned()], ..SessionMeta::default() };
    base.sessions.insert("a".to_owned(), kept);
    base.sessions.insert("b".to_owned(), SessionMeta { note: Some("also kept".to_owned()), ..SessionMeta::default() });
    save(&store, &MetaDoc::default(), base.clone());
    write(store.path(), "{ half");
    assert_eq!(load(&store).doc, MetaDoc::default(), "a malformed file reads as defaults");
    assert_eq!(read(store.path()), "{ half", "load leaves it for the user");

    let mut next = base.clone();
    next.sessions.entry("a".to_owned()).or_default().bookmarks.push("u1".to_owned());
    assert_eq!(save(&store, &base, next.clone()).doc, next, "the save healed from the window's copy");
    assert_eq!(load(&store).doc, next);
    let aside: Vec<String> = names_in(dir.path()).into_iter().filter(|n| n.ends_with(".broken")).collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(read(&dir.path().join(&aside[0])), "{ half");

    write(store.path(), "{ half");
    assert!(store.startup_sweep().is_err(), "the sweep has no copy to heal from");
    assert_eq!(read(store.path()), "{ half");

    let before = load(&store).rev;
    let healed = save(&store, &next, next.clone());
    assert_eq!((healed.doc, healed.rev), (next.clone(), before + 1), "a save that changes nothing still heals the file");
    assert_eq!(load(&store).doc, next);

    write(store.path(), "{ half");
    let session = ccm_domain::session::SessionId::new("s").unwrap_or_else(|e| panic!("{e}"));
    let command = MetaCommand::SetAlias { session, alias: Some("named".to_owned()) };
    let healed = store.apply(command).unwrap_or_else(|e| panic!("apply: {e}")).doc;
    assert_eq!(healed, alias(&MetaDoc::default(), "s", "named"), "a shorthand heals from what load showed: defaults");
    assert_eq!(load(&store).doc, healed);
}

#[test]
fn a_missing_file_in_a_dir_that_cannot_be_written_still_loads_defaults() {
    let dir = temp();
    let store = store_in(dir.path());
    make_unwritable(dir.path());
    let loaded = store.load();
    restore_dir(dir.path());
    assert_eq!(loaded.unwrap_or_else(|e| panic!("load: {e}")).doc, MetaDoc::default());
    assert!(names_in(dir.path()).is_empty(), "{:?}", names_in(dir.path()));
}

#[test]
fn an_unreadable_file_is_never_written_over() {
    let dir = temp();
    let store = store_in(dir.path());
    let doc = alias(&MetaDoc::default(), "s", "mine");
    save(&store, &MetaDoc::default(), doc.clone());
    make_unreadable(store.path());
    assert!(store.load().is_err());
    assert!(store.save(&doc, alias(&doc, "t", "lost")).is_err());
    restore(store.path());
    assert_eq!(load(&store).doc, doc);
}

#[test]
fn the_startup_sweep_drops_pending_entries_and_old_temps_only() {
    let dir = temp();
    let store = store_in(dir.path());
    let mut doc = alias(&MetaDoc::default(), "11111111-2222-4333-8444-555555555555", "kept");
    doc.sessions.insert("pending:abc".to_owned(), SessionMeta { tags: vec!["t".to_owned()], ..SessionMeta::default() });
    save(&store, &MetaDoc::default(), doc.clone());
    let (old, young) = (tmp_path(store.path(), 1), tmp_path(store.path(), 2));
    write(&old, "{ half");
    write(&young, "{ in flight");
    let hour_ago = SystemTime::now() - Duration::from_secs(3600);
    let file = std::fs::File::options().write(true).open(&old).unwrap_or_else(|e| panic!("{e}"));
    file.set_modified(hour_ago).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(load(&store).doc, doc, "load never drops a pending entry: another window's tab may be live");

    let swept = store.startup_sweep().unwrap_or_else(|e| panic!("sweep: {e}")).doc;
    assert_eq!(swept.sessions.keys().collect::<Vec<_>>(), ["11111111-2222-4333-8444-555555555555"]);
    assert_eq!(names_in(dir.path()), ["session-meta.json", "session-meta.json.2.tmp"]);
}

/// Documents of very different sizes, so a write landing over another's would leave a torn tail.
fn sized_docs() -> Vec<MetaDoc> {
    (0..4)
        .map(|w| {
            let mut doc = MetaDoc::default();
            for i in 0..w * 40 + 1 {
                doc.sessions.insert(format!("s{i}"), SessionMeta { alias: Some("x".repeat(w * 50 + 1)), ..SessionMeta::default() });
            }
            doc
        })
        .collect()
}

/// One writer per document against `path` while a reader parses the file raw; the unparseable reads.
fn torn_reads(path: &Path, write: impl Fn(usize, &MetaDoc) + Sync) -> usize {
    let docs = sized_docs();
    write(0, &docs[0]);
    std::thread::scope(|s| {
        for (w, doc) in docs.iter().enumerate() {
            let write = &write;
            s.spawn(move || (0..15).for_each(|_| write(w, doc)));
        }
        let reader = s.spawn(|| {
            (0..400).filter(|_| std::fs::read_to_string(path).is_ok_and(|t| serde_json::from_str::<MetaDoc>(&t).is_err())).count()
        });
        reader.join().unwrap_or_else(|_| panic!("the reader panicked"))
    })
}

#[test]
fn concurrent_saves_never_expose_a_torn_file() {
    let dir = temp();
    let store = store_in(dir.path());
    let torn = torn_reads(store.path(), |_, doc| {
        let current = load(&store).doc;
        save(&store, &current, doc.clone());
    });
    assert_eq!(torn, 0);
}

#[test]
fn writes_from_two_processes_never_expose_a_torn_file() {
    // Each writer stands in for its own process: its own temp name and no shared lock.
    let dir = temp();
    let path = dir.path().join("session-meta.json");
    let torn = torn_reads(&path, |w, doc| {
        let json = serde_json::to_string_pretty(doc).unwrap_or_else(|e| panic!("{e}"));
        let _ = write_via(&tmp_path(&path, u32::try_from(w).unwrap_or(0) + 4_000_000), &path, json.as_bytes());
    });
    assert_eq!(torn, 0);
}
