//! `chat-info.json`: each provider's info survives a restart; a malformed cache reads as empty and the next save heals it;
//! `chat-info.rune.json` is read while `chat-info.json` is missing, malformed (the Tauri app's per-root cache) or holds no
//! provider, and saves go to `chat-info.json`.

use std::collections::BTreeMap;

use ccm_core::persist::{ConfigDir, InfoStore};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatInfo, ModelChoice};

use super::{names_in, read, temp, write};

#[test]
fn infos_round_trip_and_a_broken_cache_reads_empty() {
    let dir = temp();
    let path = dir.path().join("chat-info.json");
    let store = InfoStore::new(&path);
    assert!(store.load().unwrap_or_else(|e| panic!("{e}")).is_empty());
    let model = ModelChoice {
        id: "claude-opus-4-5".into(),
        label: "Opus 4.5".into(),
        efforts: vec!["high".into()],
        description: None,
        resolved: None,
        default_effort: None,
    };
    let info = ChatInfo { provider: Provider::Claude, version: Some("2.1.332".into()), models: vec![model], ..ChatInfo::default() };
    store.save(&BTreeMap::from([(Provider::Claude, info.clone())])).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(InfoStore::new(&path).load().unwrap_or_else(|e| panic!("{e}")).get(&Provider::Claude), Some(&info));
    write(&path, "nope");
    assert!(store.load().unwrap_or_else(|e| panic!("{e}")).is_empty());
}

#[test]
fn the_rune_named_cache_is_read_until_chat_info_json_exists_and_saves_go_to_chat_info_json() {
    let dir = temp();
    let config = ConfigDir::new(dir.path());
    let (path, rune) = (config.chat_info_json(), config.rune_chat_info_json());
    let info = |version: &str| ChatInfo { provider: Provider::Claude, version: Some(version.into()), ..ChatInfo::default() };
    InfoStore::new(&rune).save(&BTreeMap::from([(Provider::Claude, info("2.1.300"))])).unwrap_or_else(|e| panic!("{e}"));
    let store = InfoStore::with_fallback(&path, &rune);
    let carried = store.load().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(carried.get(&Provider::Claude), Some(&info("2.1.300")), "the Rune-named cache carries over");
    assert!(!path.exists(), "a load writes nothing");

    store.save(&BTreeMap::from([(Provider::Claude, info("2.1.340"))])).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        names_in(dir.path()),
        ["chat-info.json", "chat-info.rune.json"],
        "the save lands in chat-info.json, the old file left as it was"
    );
    assert_eq!(InfoStore::new(&rune).load().unwrap_or_else(|e| panic!("{e}")).get(&Provider::Claude), Some(&info("2.1.300")));
    assert_eq!(
        store.load().unwrap_or_else(|e| panic!("{e}")).get(&Provider::Claude),
        Some(&info("2.1.340")),
        "chat-info.json wins once it exists"
    );

    write(&path, "nope");
    assert_eq!(
        store.load().unwrap_or_else(|e| panic!("{e}")).get(&Provider::Claude),
        Some(&info("2.1.300")),
        "a malformed one reads the old"
    );
}

#[test]
fn a_tauri_chat_info_json_beside_the_rune_cache_reads_the_rune_cache_until_the_next_save_replaces_it() {
    let dir = temp();
    let config = ConfigDir::new(dir.path());
    let (path, rune) = (config.chat_info_json(), config.rune_chat_info_json());
    let info = ChatInfo { provider: Provider::Claude, version: Some("2.1.332".into()), ..ChatInfo::default() };
    InfoStore::new(&rune).save(&BTreeMap::from([(Provider::Claude, info.clone())])).unwrap_or_else(|e| panic!("{e}"));
    // The Tauri app's cache: one entry per Claude config root, not per provider.
    let tauri = r#"{"/Users/me/.claude": {"models": [{"value": "opus", "displayName": "Opus"}], "commands": [], "version": "2.1.300"}}"#;
    let store = InfoStore::with_fallback(&path, &rune);
    for (shape, text) in [("the Tauri app's per-root cache", tauri), ("a cache of no provider", "{}")] {
        write(&path, text);
        let loaded = store.load().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(loaded.get(&Provider::Claude), Some(&info), "{shape} in chat-info.json reads chat-info.rune.json");
        assert_eq!(read(&path), text, "a load leaves {shape} alone");
    }

    let next = ChatInfo { version: Some("2.1.340".into()), ..info };
    store.save(&BTreeMap::from([(Provider::Claude, next.clone())])).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(InfoStore::new(&path).load().unwrap_or_else(|e| panic!("{e}")).get(&Provider::Claude), Some(&next), "the save replaces it");
    assert_eq!(store.load().unwrap_or_else(|e| panic!("{e}")).get(&Provider::Claude), Some(&next));
}

#[test]
fn a_cached_agy_list_with_an_id_per_level_loads_one_row_per_model() {
    let dir = temp();
    let path = dir.path().join("chat-info.json");
    let choice = |id: &str, label: &str| ModelChoice {
        id: id.into(),
        label: label.into(),
        efforts: Vec::new(),
        description: None,
        resolved: None,
        default_effort: None,
    };
    let models = vec![choice("gemini-4-neon-high", "Gemini 4 Neon (High)"), choice("gemini-4-neon-low", "Gemini 4 Neon (Low)")];
    let info = ChatInfo { provider: Provider::Agy, models, default_model: Some("gemini-4-neon-high".into()), ..ChatInfo::default() };
    InfoStore::new(&path).save(&BTreeMap::from([(Provider::Agy, info)])).unwrap_or_else(|e| panic!("{e}"));
    let loaded = InfoStore::new(&path).load().unwrap_or_else(|e| panic!("{e}"));
    let agy = loaded.get(&Provider::Agy).unwrap_or_else(|| panic!("no agy info"));
    let neon = ModelChoice { efforts: vec!["low".into(), "high".into()], ..choice("gemini-4-neon", "Gemini 4 Neon") };
    assert_eq!((agy.models.as_slice(), agy.default_model.as_deref()), (&[neon][..], Some("gemini-4-neon")));
}
