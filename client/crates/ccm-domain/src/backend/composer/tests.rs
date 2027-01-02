//! The composer document's edits, its sweep and its wire shape, and where a draft moves between keys.

use super::*;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn set(key: &str, text: &str) -> ComposerCommand {
    ComposerCommand::SetDraft { key: key.into(), text: text.into(), attachments: Vec::new() }
}

fn moved(from: &str, to: &str) -> ComposerCommand {
    ComposerCommand::MoveDraft { from: from.into(), to: to.into() }
}

fn pick(model: &str, at_ms: i64) -> Pick {
    Pick { model: Some(model.into()), effort: Some("high".into()), at_ms, ..Pick::default() }
}

#[test]
fn keys_name_a_session_a_folder_and_each_providers_default() {
    let session = SessionId::new("0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(session_key(&session), "0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10");
    assert_eq!(folder_key("/w/app"), "new:/w/app");
    let lazy = lazy_key("dev", Some("019a"), 0);
    assert_eq!(lazy_key(&automation_space("dev"), None, 0), "lazy:automation/dev");
    assert_eq!((lazy_key("dev", None, 0).as_str(), lazy.as_str()), ("lazy:dev", "lazy:dev:019a"));
    assert_eq!(tab_key(&lazy, Provider::Codex), "lazy:dev:019a#codex");
    assert!(SessionId::new(lazy).is_err(), "never taken for a session's");
    assert_eq!(
        (start_key("/w/app", Provider::Claude), start_key("/w/app", Provider::Agy)),
        ("new:/w/app#claude".into(), "new:/w/app#agy".into())
    );
    assert_eq!((default_key(Provider::Claude), default_key(Provider::Agy)), ("default:claude".into(), "default:agy".into()));
}

#[test]
fn each_seat_of_a_target_has_a_key_that_names_it_alone() {
    let targets = [("dev", None), ("dev", Some("019a")), ("dev", Some("1")), ("de", None), ("de", Some("019a"))];
    for (space, repo) in targets {
        for seat in [0, 1, 12] {
            let key = lazy_key(space, repo, seat);
            assert!(SessionId::new(key.clone()).is_err(), "{key}");
            for (other_space, other_repo) in targets {
                let same = (other_space, other_repo) == (space, repo);
                assert_eq!(lazy_seat(other_space, other_repo, &key), same.then_some(seat), "{key} read as {other_space} {other_repo:?}");
            }
        }
    }
    for key in ["lazy:dev::0", "lazy:dev::+1", "lazy:dev::01", "lazy:dev::", "lazy:dev#codex", "new:/dev"] {
        assert_eq!(lazy_seat("dev", None, key), None, "{key}");
    }
}

#[test]
fn a_draft_is_stamped_when_it_changes_and_an_empty_one_is_removed() {
    let doc = ComposerDoc::default().edited(set("s1", "hello"), 10);
    assert_eq!(doc.drafts.get("s1"), Some(&Draft { text: "hello".into(), at_ms: 10, ..Draft::default() }));
    assert_eq!(doc.edited(set("s1", "hello"), 20), doc, "the same text keeps its time");
    assert_eq!(doc.edited(set("s1", "hello!"), 20).drafts["s1"].at_ms, 20);
    let other = doc.edited(set("s2", "there"), 30);
    assert_eq!((other.draft("s1"), other.draft("s2")), ("hello", "there"), "keys never clobber each other");
    assert!(!other.edited(set("s1", ""), 40).drafts.contains_key("s1"));
    assert_eq!(ComposerDoc::default().edited(set("s1", ""), 1), ComposerDoc::default());
}

#[test]
fn a_draft_moves_only_into_an_empty_box() {
    let carried = ComposerDoc::default().edited(set("new:/w", "carried"), 1).edited(moved("new:/w", "s1"), 2);
    assert_eq!((carried.draft("new:/w"), carried.draft("s1")), ("", "carried"));
    let second = carried.edited(set("new:/w", "second"), 3);
    assert_eq!(second.edited(moved("new:/w", "s1"), 4), second, "s1 keeps its own text and new:/w keeps \"second\"");
    let blank = ComposerDoc::default().edited(set("a", "text"), 1).edited(set("b", "   "), 1);
    assert_eq!(blank.edited(moved("a", "b"), 2).draft("b"), "text", "a blank box is empty");
    assert_eq!(carried.edited(moved("s1", "s1"), 5), carried);
    assert_eq!(ComposerDoc::default().edited(moved("x", "y"), 1), ComposerDoc::default(), "nothing to move");
}

#[test]
fn a_pick_stays_where_the_draft_moves_from() {
    let doc = ComposerDoc::default()
        .edited(ComposerCommand::SetPick { key: "new:/w".into(), pick: Some(pick("gemini-4-neon-high", 5)) }, 5)
        .edited(set("new:/w", "draft"), 6);
    let moved_doc = doc.edited(moved("new:/w", "s1"), 7);
    assert_eq!(moved_doc.draft("s1"), "draft");
    assert_eq!(moved_doc.picks.keys().collect::<Vec<_>>(), ["new:/w"], "a folder's old pick never becomes a session's");
}

#[test]
fn a_sessions_pick_wins_over_what_it_ran_on_which_wins_over_its_providers_default() {
    let doc = ComposerDoc::default()
        .edited(ComposerCommand::SetPick { key: default_key(Provider::Claude), pick: Some(pick("opus", 1)) }, 1)
        .edited(ComposerCommand::SetPick { key: "s1".into(), pick: Some(pick("haiku", 2)) }, 2);
    let ran = pick("fable", 0);
    let model = |key: &str, provider, ran| doc.pick_for(key, provider, ran, false).and_then(|p| p.model.clone());
    assert_eq!(model("s1", Provider::Claude, Some(&ran)).as_deref(), Some("haiku"), "the session's own pick");
    assert_eq!(model("s2", Provider::Claude, Some(&ran)).as_deref(), Some("fable"), "what its file says it ran on");
    assert_eq!(model("s2", Provider::Claude, None).as_deref(), Some("opus"), "the provider's default");
    assert_eq!(model("s2", Provider::Agy, None), None);
}

/// A terminal may have switched an OpenCode session since its last reply, which the session itself keeps.
#[test]
fn an_opencode_session_is_told_only_what_was_picked_for_it_and_a_new_one_its_default() {
    let doc = ComposerDoc::default()
        .edited(ComposerCommand::SetPick { key: default_key(Provider::OpenCode), pick: Some(pick("v/default", 1)) }, 1)
        .edited(ComposerCommand::SetPick { key: "picked".into(), pick: Some(pick("v/picked", 2)) }, 2);
    let ran = pick("v/ran", 0);
    let model = |pick: Option<&Pick>| pick.and_then(|p| p.model.clone()).unwrap_or_default();
    let of = |key: &str, ran, new| {
        [doc.pick_for(key, Provider::OpenCode, ran, new), doc.replay_for(key, Provider::OpenCode, ran, new)].map(model)
    };
    assert_eq!(of("picked", Some(&ran), false), ["v/picked", "v/picked"]);
    assert_eq!(of("listed", Some(&ran), false), ["v/ran", ""], "shown, and left to the session");
    assert_eq!(of("listed", None, false), ["", ""], "the default is a new session's");
    assert_eq!(of("new", None, true), ["v/default", "v/default"]);
    let claude = doc.replay_for("listed", Provider::Claude, Some(&ran), false);
    assert_eq!(model(claude), "v/ran", "another CLI is told what the session ran on");
}

#[test]
fn a_start_screen_opens_on_the_tab_whose_pick_changed_last_and_each_tab_falls_back_to_its_default() {
    let at = |key: String, model: &str, at_ms| ComposerCommand::SetPick { key, pick: Some(pick(model, at_ms)) };
    let doc = ComposerDoc::default().edited(at(default_key(Provider::Agy), "gemini-4-neon", 1), 1);
    assert_eq!(doc.start_provider("/w"), None, "no tab picked yet: the caller's default");
    let doc = doc.edited(at(start_key("/w", Provider::Agy), "gemini-4-carbon", 5), 5);
    let doc = doc.edited(at(start_key("/w", Provider::Claude), "opus", 3), 3);
    assert_eq!(doc.start_provider("/w"), Some(Provider::Agy), "the newer of the two");
    assert_eq!(doc.start_provider("/elsewhere"), None, "per folder");
    let doc = doc.edited(at(start_key("/w", Provider::Claude), "fable", 9), 9);
    assert_eq!(doc.start_provider("/w"), Some(Provider::Claude));
    let agy = doc.pick_for(&start_key("/elsewhere", Provider::Agy), Provider::Agy, None, true).and_then(|p| p.model.as_deref());
    assert_eq!(agy, Some("gemini-4-neon"), "an untouched tab reads its provider's default");
}

#[test]
fn the_sweep_drops_what_is_older_than_thirty_days_but_never_a_default() {
    let now = 100 * DAY_MS;
    let doc = ComposerDoc::default()
        .edited(set("fresh", "a"), now - 30 * DAY_MS)
        .edited(set("stale", "b"), now - 30 * DAY_MS - 1)
        .edited(ComposerCommand::SetPick { key: "old".into(), pick: Some(pick("sonnet", now - 31 * DAY_MS)) }, 0)
        .edited(ComposerCommand::SetPick { key: "new:/w".into(), pick: Some(pick("sonnet", now)) }, 0)
        .edited(ComposerCommand::SetPick { key: default_key(Provider::Agy), pick: Some(pick("gemini", 0)) }, 0);
    let swept = doc.swept(now);
    assert_eq!(swept.drafts.keys().collect::<Vec<_>>(), ["fresh"]);
    assert_eq!(swept.picks.keys().collect::<Vec<_>>(), ["default:agy", "new:/w"]);
    assert_eq!(swept.swept(now), swept, "a second sweep changes nothing");
}

#[test]
fn the_document_and_its_commands_round_trip_and_a_partial_file_reads() {
    let doc = ComposerDoc::default()
        .edited(set("s1", "line one\nline two"), 7)
        .edited(ComposerCommand::SetPick { key: "s1".into(), pick: Some(pick("opus", 8)) }, 8);
    let json = serde_json::to_value(&doc).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(json["drafts"]["s1"], serde_json::json!({"text": "line one\nline two", "at_ms": 7}));
    let back: ComposerDoc = serde_json::from_value(json).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(back, doc);
    let partial: ComposerDoc = serde_json::from_str(r#"{"picks":{"s":{"at_ms":3}}}"#).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((partial.version, partial.picks["s"].clone()), (1, Pick { at_ms: 3, ..Pick::default() }));
    for command in [
        ComposerCommand::Load,
        set("k", "t"),
        moved("a", "b"),
        ComposerCommand::SetPick { key: "k".into(), pick: None },
        ComposerCommand::SetCreation { key: "k".into(), id: Some("c".into()) },
    ] {
        let json = serde_json::to_value(&command).unwrap_or_else(|e| panic!("{e}"));
        let back: ComposerCommand = serde_json::from_value(json).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(back, command);
    }
    let json = serde_json::to_value(moved("a", "b")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(json["op"], "move_draft");
}

#[test]
fn a_picks_ultracode_round_trips_and_a_pick_without_it_writes_no_key() {
    let on = Pick { ultracode: Some(true), ..pick("opus", 1) };
    let json = serde_json::to_value(&on).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(json["ultracode"], true);
    assert_eq!(serde_json::from_value::<Pick>(json).unwrap_or_else(|e| panic!("{e}")), on);
    let plain = serde_json::to_value(pick("opus", 1)).unwrap_or_else(|e| panic!("{e}"));
    assert!(plain.get("ultracode").is_none(), "{plain}");
}

#[test]
fn a_stored_pick_that_holds_a_mode_still_loads_without_it() {
    let doc: ComposerDoc =
        serde_json::from_str(r#"{"picks":{"default:agy":{"model":"gemini-4-neon","effort":null,"mode":"plan","at_ms":4}}}"#)
            .unwrap_or_else(|e| panic!("{e}"));
    let loaded = Pick { model: Some("gemini-4-neon".into()), at_ms: 4, ..Pick::default() };
    assert_eq!(doc.picks.get("default:agy"), Some(&loaded));
    let json = serde_json::to_value(&loaded).unwrap_or_else(|e| panic!("{e}"));
    assert!(json.get("mode").is_none(), "{json}");
}

#[test]
fn a_pending_creation_outlives_its_draft_s_edits_until_it_is_cleared_or_ages_out() {
    let created = |id: Option<&str>| ComposerCommand::SetCreation { key: "lazy:dev".into(), id: id.map(str::to_owned) };
    let doc = ComposerDoc::default().edited(set("lazy:dev", "first"), 1).edited(created(Some("c1")), 2);
    assert_eq!(doc.creation("lazy:dev"), Some("c1"));
    assert_eq!(doc.edited(set("lazy:dev", "edited"), 3).creation("lazy:dev"), Some("c1"));
    assert_eq!(doc.edited(moved("lazy:dev", "s1"), 3).creation("s1"), None, "it is the start screen's, not the prompt's");
    assert_eq!(doc.edited(created(None), 3).creations, BTreeMap::new());
    assert_eq!(doc.swept(2 + MAX_AGE_MS).creation("lazy:dev"), Some("c1"));
    assert_eq!(doc.swept(3 + MAX_AGE_MS).creation("lazy:dev"), None);

    let json = serde_json::to_value(&doc).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(json["creations"], serde_json::json!({"lazy:dev": {"id": "c1", "at_ms": 2}}));
    assert_eq!(serde_json::from_value::<ComposerDoc>(json).unwrap_or_else(|e| panic!("{e}")), doc);
    let older: ComposerDoc = serde_json::from_str(r#"{"version":1,"drafts":{},"picks":{}}"#).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(older, ComposerDoc::default());
    let plain = serde_json::to_value(older).unwrap_or_else(|e| panic!("{e}"));
    assert!(plain.get("creations").is_none(), "{plain}");
}

fn stash(id: &str, text: &str, blobs: &[&str]) -> StashEntry {
    StashEntry {
        id: id.into(),
        text: text.into(),
        attachments: blobs
            .iter()
            .map(|b| StashAttachment { blob: (*b).into(), name: Some("shot.png".into()), media_type: "image/png".into(), bytes: 128 })
            .collect(),
        at_ms: 0,
    }
}

#[test]
fn stashes_are_lifo_deduped_capped_and_removed_cleanly() {
    let mut doc = ComposerDoc::default();
    // Empty entry is ignored.
    doc = doc.edited(ComposerCommand::PushStash { key: "s1".into(), entry: stash("e0", "   ", &[]) }, 1);
    assert!(doc.stashes("s1").is_empty());

    // Push 22 distinct entries: LIFO, capped at STASH_MAX_ITEMS (20), oldest evicted.
    for i in 0..22 {
        let entry = stash(&format!("id-{i}"), &format!("prompt {i}"), &[]);
        doc = doc.edited(ComposerCommand::PushStash { key: "s1".into(), entry }, i as i64 + 10);
    }
    assert_eq!(doc.stashes("s1").len(), STASH_MAX_ITEMS);
    assert_eq!(doc.stashes("s1")[0].text, "prompt 21");
    assert_eq!(doc.stashes("s1")[19].text, "prompt 2");

    // Duplicate content bumps to top with updated timestamp instead of duplicating.
    let dup = stash("id-dup", "  prompt 5  ", &[]);
    doc = doc.edited(ComposerCommand::PushStash { key: "s1".into(), entry: dup }, 999);
    assert_eq!(doc.stashes("s1").len(), STASH_MAX_ITEMS);
    assert_eq!(doc.stashes("s1")[0].id, "id-dup");
    assert_eq!(doc.stashes("s1")[0].at_ms, 999);
    assert_eq!(doc.stashes("s1").iter().filter(|e| e.text.trim() == "prompt 5").count(), 1);

    // Image-only stashes are allowed and dedup considers attachment blobs.
    let img1 = stash("img-1", "", &["aaa.png"]);
    let img2 = stash("img-2", "", &["bbb.png"]);
    doc = doc.edited(ComposerCommand::PushStash { key: "s2".into(), entry: img1 }, 10);
    doc = doc.edited(ComposerCommand::PushStash { key: "s2".into(), entry: img2 }, 20);
    assert_eq!(doc.stashes("s2").len(), 2);
    assert_eq!(doc.blobs(), BTreeSet::from(["aaa.png", "bbb.png"]));

    // Remove by id and clear all.
    doc = doc.edited(ComposerCommand::RemoveStash { key: "s2".into(), id: "img-1".into() }, 30);
    assert_eq!(doc.stashes("s2").len(), 1);
    doc = doc.edited(ComposerCommand::RemoveStash { key: "s2".into(), id: "img-2".into() }, 31);
    assert!(!doc.stashes.contains_key("s2"), "empty stash key drops from map");

    doc = doc.edited(ComposerCommand::ClearStashes { key: "s1".into() }, 40);
    assert!(!doc.stashes.contains_key("s1"));
}

#[test]
fn stashes_follow_move_draft_rekey_and_thirty_day_sweep() {
    let now = 100 * DAY_MS;
    let doc = ComposerDoc::default()
        .edited(ComposerCommand::PushStash { key: "new:/w".into(), entry: stash("a", "first", &["b1.png"]) }, now - 5)
        .edited(ComposerCommand::PushStash { key: "new:/w".into(), entry: stash("b", "second", &[]) }, now - 1)
        .edited(ComposerCommand::PushStash { key: "s1".into(), entry: stash("c", "old", &[]) }, now - 31 * DAY_MS);

    let moved_doc = doc.edited(moved("new:/w", "s1"), now);
    assert!(moved_doc.stashes("new:/w").is_empty());
    assert_eq!(moved_doc.stashes("s1").iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["b", "a", "c"]);

    let from = SessionId::new("s1").unwrap_or_else(|e| panic!("{e}"));
    let to = SessionId::new("s2").unwrap_or_else(|e| panic!("{e}"));
    let rekeyed = moved_doc.rekeyed(&from, &to, now);
    assert!(rekeyed.stashes("s1").is_empty());
    assert_eq!(rekeyed.stashes("s2").len(), 3);

    let swept = rekeyed.swept(now);
    assert_eq!(swept.stashes("s2").iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);

    // Backward-compatible serde: older composer.json without `stashes` loads cleanly, and empty stashes omits the key.
    let plain = serde_json::to_value(ComposerDoc::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(plain.get("stashes").is_none(), "{plain}");
    let back: ComposerDoc = serde_json::from_str(r#"{"version":1,"drafts":{},"picks":{}}"#).unwrap_or_else(|e| panic!("{e}"));
    assert!(back.stashes.is_empty());

    // New ComposerCommand variants round-trip.
    for command in [
        ComposerCommand::PushStash { key: "k".into(), entry: stash("id", "hi", &["a.png"]) },
        ComposerCommand::RemoveStash { key: "k".into(), id: "id".into() },
        ComposerCommand::ClearStashes { key: "k".into() },
    ] {
        let json = serde_json::to_value(&command).unwrap_or_else(|e| panic!("{e}"));
        let back: ComposerCommand = serde_json::from_value(json).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(back, command);
    }
}

fn image(blob: &str) -> StashAttachment {
    StashAttachment { blob: blob.into(), name: Some("shot.png".into()), media_type: "image/png".into(), bytes: 128 }
}

fn set_with(key: &str, text: &str, blobs: &[&str]) -> ComposerCommand {
    ComposerCommand::SetDraft { key: key.into(), text: text.into(), attachments: blobs.iter().map(|b| image(b)).collect() }
}

#[test]
fn a_draft_of_images_alone_is_stored_moved_and_kept_like_any_other() {
    let doc = ComposerDoc::default().edited(set_with("new:/w", "", &["a.png"]), 10);
    assert!(doc.has_draft("new:/w"));
    assert_eq!((doc.draft("new:/w"), doc.draft_attachments("new:/w")), ("", &[image("a.png")][..]));
    assert_eq!(doc.edited(set_with("new:/w", "", &["a.png"]), 20), doc, "the same images keep its time");
    assert_eq!(doc.edited(set_with("new:/w", "", &["b.png"]), 20).drafts["new:/w"].at_ms, 20, "another image is a change");
    assert_eq!(doc.swept(10 + MAX_AGE_MS), doc);
    assert!(doc.swept(11 + MAX_AGE_MS).drafts.is_empty());

    let moved_doc = doc.edited(moved("new:/w", "s1"), 20);
    assert_eq!((moved_doc.has_draft("new:/w"), moved_doc.draft_attachments("s1")), (false, &[image("a.png")][..]));
    let taken = doc.edited(set_with("s1", "", &["b.png"]), 15).edited(moved("new:/w", "s1"), 20);
    assert_eq!(taken.draft_attachments("s1"), [image("b.png")], "a box holding an image is no empty box");
    assert!(taken.has_draft("new:/w"), "what could not move stays");
    let blank = doc.edited(set("s1", "  "), 15).edited(moved("new:/w", "s1"), 20);
    assert_eq!((blank.draft("s1"), blank.draft_attachments("s1")), ("", &[image("a.png")][..]), "whitespace alone is one");

    let (from, to) = (SessionId::new("s1").unwrap_or_else(|e| panic!("{e}")), SessionId::new("s2").unwrap_or_else(|e| panic!("{e}")));
    assert_eq!(moved_doc.rekeyed(&from, &to, 30).draft_attachments("s2"), [image("a.png")]);
    assert!(!moved_doc.edited(set("s1", ""), 40).drafts.contains_key("s1"), "no text and no image removes it");
}

#[test]
fn a_blob_is_named_while_any_draft_or_stash_holds_it() {
    let push = ComposerCommand::PushStash { key: "s1".into(), entry: stash("e", "", &["shared.png", "stash.png"]) };
    let doc = ComposerDoc::default().edited(set_with("s1", "", &["shared.png", "draft.png"]), 1).edited(push, 2);
    assert_eq!(doc.blobs(), BTreeSet::from(["draft.png", "shared.png", "stash.png"]));
    let sent = doc.edited(set("s1", ""), 3);
    assert_eq!(sent.blobs(), BTreeSet::from(["shared.png", "stash.png"]));
    let dropped = doc.edited(ComposerCommand::ClearStashes { key: "s1".into() }, 3);
    assert_eq!(dropped.blobs(), BTreeSet::from(["draft.png", "shared.png"]));
}

#[test]
fn a_drafts_wire_and_file_shapes_name_its_images_only_when_it_has_any() {
    let json = |v: &ComposerCommand| serde_json::to_value(v).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(json(&set("k", "hi")), serde_json::json!({"op": "set_draft", "key": "k", "text": "hi"}), "what an older daemon reads");
    let older: ComposerCommand =
        serde_json::from_value(serde_json::json!({"op": "set_draft", "key": "k", "text": "hi"})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(older, set("k", "hi"));
    let with = set_with("k", "", &["a.png"]);
    assert_eq!(serde_json::from_value::<ComposerCommand>(json(&with)).unwrap_or_else(|e| panic!("{e}")), with);

    let legacy = r#"{"version":1,"drafts":{"s1":{"text":"half","at_ms":5}},"picks":{}}"#;
    let doc: ComposerDoc = serde_json::from_str(legacy).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(doc.drafts["s1"], Draft { text: "half".into(), at_ms: 5, ..Draft::default() });
    assert_eq!(serde_json::to_string(&doc).unwrap_or_else(|e| panic!("{e}")), legacy);
    let images = doc.edited(set_with("s1", "", &["a.png"]), 6);
    let back = serde_json::to_value(&images).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(back["drafts"]["s1"]["text"], "", "an older app needs the text field");
    assert_eq!(serde_json::from_value::<ComposerDoc>(back).unwrap_or_else(|e| panic!("{e}")), images);
    let partial: Draft = serde_json::from_str(r#"{"at_ms":1}"#).unwrap_or_else(|e| panic!("{e}"));
    assert!(partial.is_empty());
}
