//! `returned.json`: keep appends per session, take hands the texts back once and removes the file when it is empty, a
//! malformed file is set aside before a keep replaces it, and two takers never both get one session's texts. The ids of
//! prompts handed back live beside it, leaving the shared file's shape as the Tauri app reads it.

use ccm_core::persist::ReturnedStore;
use ccm_domain::backend::chat::PromptId;

use super::{names_in, read, temp, write};
use crate::sid;

fn texts(t: &[&str]) -> Vec<String> {
    t.iter().map(|s| (*s).to_owned()).collect()
}

fn take(store: &ReturnedStore, id: &str) -> Vec<String> {
    store.take(&sid(id)).unwrap_or_else(|e| panic!("take: {e}"))
}

fn keep(store: &ReturnedStore, id: &str, t: &[&str]) {
    store.keep(&sid(id), texts(t)).unwrap_or_else(|e| panic!("keep: {e}"));
}

#[test]
fn keep_then_take_returns_the_texts_in_order_once_and_appends_across_keeps() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    keep(&store, "s1", &["one", "two"]);
    keep(&store, "s1", &["three"]);
    assert_eq!(take(&store, "s1"), texts(&["one", "two", "three"]));
    assert!(take(&store, "s1").is_empty());
}

#[test]
fn sessions_are_kept_apart_and_the_file_goes_with_the_last_one() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    store.keep_all([(sid("s1"), texts(&["a"])), (sid("s2"), texts(&["b"])), (sid("s3"), Vec::new())]).unwrap_or_else(|e| panic!("{e}"));
    let on_disk: serde_json::Value = serde_json::from_str(&read(store.path())).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(on_disk, serde_json::json!({"s1": ["a"], "s2": ["b"]}));
    assert_eq!(take(&store, "s2"), texts(&["b"]));
    assert!(store.path().exists());
    assert_eq!(take(&store, "s1"), texts(&["a"]));
    assert!(!store.path().exists(), "the file goes once nothing is kept");
    assert!(names_in(dir.path()).is_empty(), "{:?}", names_in(dir.path()));
}

#[test]
fn nothing_to_keep_writes_no_file() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    keep(&store, "s1", &[]);
    assert!(!store.path().exists());
}

#[test]
fn a_malformed_file_returns_nothing_and_is_set_aside_before_a_keep() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    assert!(take(&store, "s1").is_empty(), "a missing file keeps nothing");
    write(store.path(), "not json");
    assert!(take(&store, "s1").is_empty());
    assert_eq!(read(store.path()), "not json", "a take leaves a malformed file alone");
    keep(&store, "s1", &["kept"]);
    let aside: Vec<String> = names_in(dir.path()).into_iter().filter(|n| n.ends_with(".broken")).collect();
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(read(&dir.path().join(&aside[0])), "not json");
    assert_eq!(take(&store, "s1"), texts(&["kept"]));
}

#[test]
fn two_takers_at_once_hand_the_texts_to_one_of_them() {
    let dir = temp();
    let path = dir.path().join("returned.json");
    for round in 0..20 {
        let store = ReturnedStore::new(&path);
        keep(&store, "s", &["only once"]);
        let barrier = std::sync::Barrier::new(2);
        let got: Vec<Vec<String>> = std::thread::scope(|s| {
            let takers: Vec<_> = (0..2)
                .map(|_| {
                    let (barrier, path) = (&barrier, &path);
                    s.spawn(move || {
                        barrier.wait();
                        take(&ReturnedStore::new(path), "s")
                    })
                })
                .collect();
            takers.into_iter().map(|t| t.join().unwrap_or_else(|_| panic!("a taker panicked"))).collect()
        });
        assert_eq!(got.concat(), texts(&["only once"]), "round {round}: {got:?}");
    }
}

fn ids(t: &[&str]) -> Vec<PromptId> {
    t.iter().map(|s| PromptId((*s).to_owned())).collect()
}

#[test]
fn handed_back_ids_are_noted_once_each_kept_until_forgotten_and_kept_out_of_the_shared_file() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    let give = |s: &str, t: &[&str]| store.give_back([(sid(s), ids(t))]).unwrap_or_else(|e| panic!("{e}"));
    give("s1", &["p1", "p2"]);
    give("s1", &["p2", "p3"]);
    give("s2", &["q1"]);
    assert!(!store.path().exists(), "returned.json keeps texts only, as the Tauri app reads it");
    assert_eq!(names_in(dir.path()), ["returned-prompts.rune.json"]);
    let noted = |s: &str| store.given_back(&sid(s)).unwrap_or_else(|e| panic!("{e}"));
    let forget = |s: &str, t: &[&str]| store.forget_given_back(&sid(s), &ids(t)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(noted("s1"), ids(&["p1", "p2", "p3"]));
    assert_eq!(noted("s1"), ids(&["p1", "p2", "p3"]), "reading keeps them");
    forget("s1", &["p1", "p3", "elsewhere"]);
    assert_eq!(noted("s1"), ids(&["p2"]));
    forget("s1", &["p2"]);
    assert!(noted("s1").is_empty());
    assert_eq!(noted("s2"), ids(&["q1"]));
    forget("s2", &["q1"]);
    assert!(names_in(dir.path()).is_empty(), "the file goes once nothing is noted");
}

#[test]
fn a_session_notes_its_newest_handed_back_ids_only() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    let many: Vec<String> = (0..70).map(|i| format!("p{i}")).collect();
    store.give_back([(sid("s"), many.iter().map(|p| PromptId(p.clone())).collect())]).unwrap_or_else(|e| panic!("{e}"));
    let kept = store.given_back(&sid("s")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((kept.len(), kept.first().map(|p| p.0.as_str())), (64, Some("p6")));
}

#[test]
fn a_returned_file_from_before_ids_were_noted_still_loads() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    write(store.path(), r#"{"s1": ["one"]}"#);
    assert!(store.given_back(&sid("s1")).unwrap_or_else(|e| panic!("{e}")).is_empty());
    assert_eq!(take(&store, "s1"), texts(&["one"]));
}
