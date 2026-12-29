//! `composer.json`: drafts and picks survive a restart (a new store on the file), the rev moves only when the file
//! changes, a load sweeps what is older than 30 days off the disk, and a malformed file is set aside.

use ccm_core::persist::{ComposerStore, StoredComposer};
use ccm_domain::Provider;
use ccm_domain::backend::composer::{ComposerCommand, ComposerDoc, MAX_AGE_MS, Pick, default_key};

use super::{names_in, read, temp, write};

const NOW: i64 = 1_800_000_000_000;

fn apply(store: &ComposerStore, command: ComposerCommand, at: i64) -> StoredComposer {
    store.apply(command, at).unwrap_or_else(|e| panic!("{e}"))
}

fn draft(key: &str, text: &str) -> ComposerCommand {
    ComposerCommand::SetDraft { key: key.into(), text: text.into() }
}

#[test]
fn drafts_and_picks_survive_a_restart_and_the_rev_moves_only_with_the_file() {
    let dir = temp();
    let path = dir.path().join("composer.json");
    let store = ComposerStore::new(&path);
    assert_eq!(apply(&store, ComposerCommand::Load, NOW), StoredComposer { rev: 0, doc: ComposerDoc::default() });
    assert!(!path.exists(), "a load of nothing writes nothing");
    assert_eq!(apply(&store, draft("s1", "half a thought"), NOW).rev, 1);
    assert_eq!(apply(&store, draft("s1", "half a thought"), NOW + 5).rev, 1, "the same text changes nothing");
    let pick = Pick { model: Some("claude-sonnet-4-5".into()), effort: Some("low".into()), at_ms: NOW, ..Pick::default() };
    let stored = apply(&store, ComposerCommand::SetPick { key: default_key(Provider::Claude), pick: Some(pick.clone()) }, NOW);
    assert_eq!(stored.rev, 2);

    let restarted = ComposerStore::new(&path).load(NOW + 1_000).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(restarted.doc.draft("s1"), "half a thought");
    assert_eq!(restarted.doc.pick_for("s9", Provider::Claude, None, false), Some(&pick));
    let on_disk: serde_json::Value = serde_json::from_str(&read(&path)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(on_disk["drafts"]["s1"]["text"], "half a thought");
}

#[test]
fn a_load_sweeps_old_entries_off_the_disk() {
    let dir = temp();
    let path = dir.path().join("composer.json");
    let store = ComposerStore::new(&path);
    apply(&store, draft("old", "stale"), NOW);
    apply(&store, draft("new:/w", "fresh"), NOW + MAX_AGE_MS);
    let swept = store.load(NOW + MAX_AGE_MS + 1).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(swept.doc.drafts.keys().collect::<Vec<_>>(), ["new:/w"]);
    assert!(!read(&path).contains("stale"), "the sweep is written back");
}

#[test]
fn a_malformed_file_is_set_aside_and_replaced() {
    let dir = temp();
    let path = dir.path().join("composer.json");
    write(&path, "{ not json");
    let store = ComposerStore::new(&path);
    let loaded = store.load(NOW).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(loaded.doc, ComposerDoc::default());
    let names = names_in(dir.path());
    assert!(names.iter().any(|n| n.starts_with("composer.json.") && n.ends_with(".broken")), "{names:?}");
    assert_eq!(apply(&store, draft("s1", "kept"), NOW).doc.draft("s1"), "kept");
}
