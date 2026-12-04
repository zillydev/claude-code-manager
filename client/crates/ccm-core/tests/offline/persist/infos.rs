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
    let model = ModelChoice { id: "claude-opus-4-5".into(), label: "Opus 4.5".into(), efforts: vec!["high".into()], description: None };
    let info = ChatInfo { provider: Provider::Claude, version: Some("2.1.332".into()), models: vec![model], ..ChatInfo::default() };
    store.save(&BTreeMap::from([(Provider::Claude, info.clone())])).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(InfoStore::new(&path).load().unwrap_or_else(|e| panic!("{e}")).get(&Provider::Claude), Some(&info));
    write(&path, "nope");
    assert!(store.load().unwrap_or_else(|e| panic!("{e}")).is_empty());
}
