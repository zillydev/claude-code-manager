//! `chat-info.rune.json`: each provider's info survives a restart; a malformed cache reads as empty and the next save heals it.

use std::collections::BTreeMap;

use ccm_core::persist::InfoStore;
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatInfo, ModelChoice};

use super::{temp, write};

#[test]
fn infos_round_trip_and_a_broken_cache_reads_empty() {
    let dir = temp();
    let path = dir.path().join("chat-info.rune.json");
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
fn a_cached_agy_list_with_an_id_per_level_loads_one_row_per_model() {
    let dir = temp();
    let path = dir.path().join("chat-info.rune.json");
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
