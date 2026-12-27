use super::{names_in, read, temp, write};
use crate::sid;
use ccm_core::persist::{ConfigDir, ParentsStore};
use serde_json::json;

#[test]
fn atomic_batch_rekeys_both_ends_and_forgets_only_deleted_children() {
    let dir = temp();
    let path = ConfigDir::new(dir.path()).spawn_parents_json();
    assert_eq!(path, dir.path().join("spawn-parents.json"));
    let store = ParentsStore::new(&path);
    store.record("self", "self").unwrap();
    assert_eq!(store.stamp().unwrap(), None);
    store.record_many([("b", "a"), ("c", "b"), ("d", "b"), ("e", "e")]).unwrap();
    let stamp = store.stamp().unwrap();
    store.record("b", "a").unwrap();
    assert_eq!(store.stamp().unwrap(), stamp, "identical backfills leave the catalog stamp alone");
    store.rekey("b", "x").unwrap();
    assert_ne!(store.stamp().unwrap(), stamp);
    store.rekey("b", "x").unwrap();
    let json: serde_json::Value = serde_json::from_str(&read(&path)).unwrap();
    assert_eq!(json, json!({"version":1,"parents":{"c":"x","d":"x","x":"a"}}));
    store.forget(&[sid("x"), sid("d")]).unwrap();
    assert_eq!(ParentsStore::new(&path).load().unwrap(), [("c".into(), "x".into())].into());
    assert!(!names_in(dir.path()).iter().any(|n| n.ends_with(".tmp")));
}

#[test]
fn malformed_data_is_kept_beside_the_repair_and_future_versions_survive() {
    let dir = temp();
    let path = ConfigDir::new(dir.path()).spawn_parents_json();
    let store = ParentsStore::new(&path);
    write(&path, "{");
    assert!(store.load().unwrap().is_empty());
    assert_eq!(read(&path), "{");
    store.record("worker", "root").unwrap();
    let broken = names_in(dir.path()).into_iter().find(|n| n.ends_with(".broken")).unwrap();
    assert_eq!(read(&dir.path().join(broken)), "{");
    assert_eq!(store.load().unwrap()["worker"], "root");
    let future = r#"{"version":2,"parents":{}}"#;
    write(&path, future);
    assert!(store.record("worker", "root").is_err());
    assert_eq!(read(&path), future);
}

#[test]
fn concurrent_handles_keep_one_anothers_edges() {
    let dir = temp();
    let path = ConfigDir::new(dir.path()).spawn_parents_json();
    std::thread::scope(|scope| {
        for i in 0..8 {
            let store = ParentsStore::new(&path);
            scope.spawn(move || store.record(&format!("child{i}"), "root").unwrap());
        }
    });
    assert_eq!(ParentsStore::new(&path).load().unwrap().len(), 8);
}
