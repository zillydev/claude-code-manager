//! `composer.json`: drafts and picks survive a restart (a new store on the file), the rev moves only when the file
//! changes, a load sweeps what is older than 30 days off the disk, an image file stays while any draft or stash names
//! it, and a malformed file is set aside.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ccm_core::persist::{ComposerStore, StoredComposer, stash_blob_name};
use ccm_domain::Provider;
use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::composer::{ComposerCommand, ComposerDoc, MAX_AGE_MS, Pick, StashAttachment, StashEntry, default_key};

use super::{names_in, read, temp, write};

const NOW: i64 = 1_800_000_000_000;

fn apply(store: &ComposerStore, command: ComposerCommand, at: i64) -> StoredComposer {
    store.apply(command, at).unwrap_or_else(|e| panic!("{e}"))
}

fn draft(key: &str, text: &str) -> ComposerCommand {
    ComposerCommand::SetDraft { key: key.into(), text: text.into(), attachments: Vec::new() }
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

/// A PNG on `store`'s disk told apart by `tag`, as a draft or a stash names it.
fn image(store: &ComposerStore, tag: u8) -> StashAttachment {
    let bytes = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, tag];
    let blob = stash_blob_name(&bytes, "image/png");
    let image = ImageAttachment { media_type: "image/png".into(), base64: STANDARD.encode(bytes) };
    store.blobs().write(&blob, &image).unwrap_or_else(|e| panic!("{e}"));
    StashAttachment { blob, name: None, media_type: "image/png".into(), bytes: bytes.len() }
}

fn draft_of(key: &str, attachments: &[&StashAttachment]) -> ComposerCommand {
    ComposerCommand::SetDraft { key: key.into(), text: String::new(), attachments: attachments.iter().map(|a| (*a).clone()).collect() }
}

fn on_disk(store: &ComposerStore, image: &StashAttachment) -> bool {
    store.blobs().dir().join(&image.blob).is_file()
}

#[test]
fn an_image_file_goes_with_the_last_draft_or_stash_naming_it() {
    let dir = temp();
    let store = ComposerStore::new(dir.path().join("composer.json"));
    let (shared, own) = (image(&store, 1), image(&store, 2));
    let entry = StashEntry { id: "e".into(), text: String::new(), attachments: vec![shared.clone()], at_ms: NOW };
    apply(&store, draft_of("s1", &[&shared, &own]), NOW);
    apply(&store, draft_of("s2", &[&shared]), NOW);
    apply(&store, ComposerCommand::PushStash { key: "s1".into(), entry }, NOW);

    apply(&store, draft_of("s1", &[&shared]), NOW);
    assert!(!on_disk(&store, &own), "an image taken off its only draft");
    apply(&store, draft_of("s1", &[]), NOW);
    assert!(on_disk(&store, &shared), "another draft and a stash still name it");
    apply(&store, draft_of("s2", &[]), NOW);
    assert!(on_disk(&store, &shared), "the stash still names it");
    apply(&store, draft_of("s3", &[&shared]), NOW);
    apply(&store, ComposerCommand::RemoveStash { key: "s1".into(), id: "e".into() }, NOW);
    assert!(on_disk(&store, &shared), "a popped stash leaves the draft its image");
    apply(&store, ComposerCommand::MoveDraft { from: "s3".into(), to: "s4".into() }, NOW);
    assert!(on_disk(&store, &shared), "a moved draft keeps it");
    apply(&store, draft_of("s4", &[]), NOW);
    assert!(!on_disk(&store, &shared), "nothing names it");
}

#[test]
fn a_load_keeps_the_images_drafts_name_and_sweeps_an_old_drafts_with_it() {
    let dir = temp();
    let path = dir.path().join("composer.json");
    let store = ComposerStore::new(&path);
    let (old, fresh, orphan) = (image(&store, 1), image(&store, 2), image(&store, 3));
    for image in [&old, &fresh, &orphan] {
        let file = std::fs::File::options().write(true).open(store.blobs().dir().join(&image.blob)).unwrap_or_else(|e| panic!("{e}"));
        file.set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap_or_else(|e| panic!("{e}"));
    }
    apply(&store, draft_of("old", &[&old]), NOW);
    apply(&store, draft_of("fresh", &[&fresh]), NOW + MAX_AGE_MS);
    let loaded = ComposerStore::new(&path).load(NOW + MAX_AGE_MS).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(loaded.doc.draft_attachments("old"), std::slice::from_ref(&old));
    assert!(on_disk(&store, &old) && on_disk(&store, &fresh) && !on_disk(&store, &orphan), "only what nothing names goes");
    let swept = ComposerStore::new(&path).load(NOW + MAX_AGE_MS + 1).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(swept.doc.drafts.keys().collect::<Vec<_>>(), ["fresh"]);
    assert!(!on_disk(&store, &old) && on_disk(&store, &fresh));
}
