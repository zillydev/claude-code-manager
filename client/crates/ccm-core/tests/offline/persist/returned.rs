//! `returned.json`: keep appends per session (a prompt under its id once), take hands the prompts back once, images
//! beside their texts, and removes the file when it is empty; a file of texts alone reads as before; a malformed file is
//! set aside before a keep replaces it, and two takers never both get one session's prompts. The ids of
//! prompts handed back live beside it in `returned-prompts.json`, read from `returned-prompts.rune.json` until the first
//! write removes that.

use ccm_core::persist::ReturnedStore;
use ccm_domain::backend::chat::{ImageAttachment, PromptId, ReturnedPrompt, returned_texts};

use super::{names_in, read, temp, write};
use crate::sid;

fn data_files(dir: &std::path::Path) -> Vec<String> {
    names_in(dir).into_iter().filter(|name| name != "returned.json.lock").collect()
}

fn texts(t: &[&str]) -> Vec<String> {
    t.iter().map(|s| (*s).to_owned()).collect()
}

fn take_all(store: &ReturnedStore, id: &str) -> Vec<ReturnedPrompt> {
    store.take(&sid(id)).unwrap_or_else(|e| panic!("take: {e}"))
}

fn take(store: &ReturnedStore, id: &str) -> Vec<String> {
    returned_texts(&take_all(store, id))
}

fn keep(store: &ReturnedStore, id: &str, t: &[&str]) {
    store.keep(&sid(id), texts(t).into_iter().map(ReturnedPrompt::from).collect()).unwrap_or_else(|e| panic!("keep: {e}"));
}

fn shot(n: &str) -> ImageAttachment {
    ImageAttachment { media_type: "image/png".into(), base64: n.into() }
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

/// Images go to disk beside their texts, named or not, an image alone with a blank text; a text alone stays a string.
#[test]
fn a_prompts_images_are_kept_beside_its_text_and_an_image_alone_is_kept() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    let with = ReturnedPrompt { text: "look".into(), images: vec![shot("one"), shot("two")] };
    let alone = ReturnedPrompt { text: String::new(), images: vec![shot("three")] };
    let plain = ReturnedPrompt::from("plain".to_owned());
    let kept = vec![(Some(PromptId("p1".into())), with.clone()), (None, alone.clone()), (None, plain.clone())];
    store.keep_all([(sid("s1"), kept)]).unwrap_or_else(|e| panic!("{e}"));
    let on_disk: serde_json::Value = serde_json::from_str(&read(store.path())).unwrap_or_else(|e| panic!("{e}"));
    let image = |n: &str| serde_json::json!({"media_type": "image/png", "base64": n});
    let expected = serde_json::json!({"s1": [
        {"prompt": "p1", "text": "look", "images": [image("one"), image("two")]},
        {"text": "", "images": [image("three")]},
        "plain",
    ]});
    assert_eq!(on_disk, expected);
    assert_eq!(take_all(&store, "s1"), [with, alone, plain]);
    assert!(!store.path().exists());
}

/// A file a build that kept texts alone wrote reads as it did: each text back with no images, a named one kept once.
#[test]
fn a_file_of_texts_alone_reads_as_texts_with_no_images() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    write(store.path(), r#"{"s1": ["plain", {"prompt": "p1", "text": "named"}], "s2": ["other"]}"#);
    let named = ReturnedPrompt::from("named".to_owned());
    store.keep_all([(sid("s1"), vec![(Some(PromptId("p1".into())), named)])]).unwrap_or_else(|e| panic!("{e}"));
    let back = take_all(&store, "s1");
    assert_eq!(returned_texts(&back), ["plain", "named"], "the named prompt is kept once");
    assert!(back.iter().all(|r| r.images.is_empty()), "{back:?}");
    assert_eq!(take(&store, "s2"), ["other"]);
    assert!(data_files(dir.path()).is_empty(), "nothing was set aside: {:?}", data_files(dir.path()));
}

#[test]
fn sessions_are_kept_apart_and_the_file_goes_with_the_last_one() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    let plain = |t: &[&str]| texts(t).into_iter().map(|t| (None, ReturnedPrompt::from(t))).collect();
    store.keep_all([(sid("s1"), plain(&["a"])), (sid("s2"), plain(&["b"])), (sid("s3"), Vec::new())]).unwrap_or_else(|e| panic!("{e}"));
    let on_disk: serde_json::Value = serde_json::from_str(&read(store.path())).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(on_disk, serde_json::json!({"s1": ["a"], "s2": ["b"]}));
    assert_eq!(take(&store, "s2"), texts(&["b"]));
    assert!(store.path().exists());
    assert_eq!(take(&store, "s1"), texts(&["a"]));
    assert!(!store.path().exists(), "the file goes once nothing is kept");
    assert!(data_files(dir.path()).is_empty(), "{:?}", data_files(dir.path()));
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
    let aside: Vec<String> = data_files(dir.path()).into_iter().filter(|n| n.ends_with(".broken")).collect();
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
    assert!(!store.path().exists(), "returned.json keeps texts only");
    assert_eq!(data_files(dir.path()), ["returned-prompts.json"]);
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
    assert!(data_files(dir.path()).is_empty(), "the file goes once nothing is noted");
}

#[test]
fn a_session_notes_every_handed_back_id_until_a_host_forgets_them() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    let many: Vec<PromptId> = (0..200).map(|i| PromptId(format!("p{i}"))).collect();
    store.give_back([(sid("s"), many.clone())]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(noted(&store, "s"), many, "none is dropped while its row may still be queued");
    store.forget_given_back(&sid("s"), &many).unwrap_or_else(|e| panic!("{e}"));
    assert!(data_files(dir.path()).is_empty(), "the file goes once a host made sure of them all");
}

#[test]
fn a_text_kept_under_its_prompt_is_kept_once_beside_plain_texts() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    keep(&store, "s1", &["plain"]);
    let named = |t: &[(&str, &str)]| {
        t.iter().map(|(id, text)| (Some(PromptId((*id).to_owned())), ReturnedPrompt::from((*text).to_owned()))).collect()
    };
    let keep_named = |t: &[(&str, &str)]| store.keep_all([(sid("s1"), named(t))]).unwrap_or_else(|e| panic!("{e}"));
    keep_named(&[("p1", "named")]);
    keep_named(&[("p1", "named"), ("p2", "another")]);
    let on_disk: serde_json::Value = serde_json::from_str(&read(store.path())).unwrap_or_else(|e| panic!("{e}"));
    let expected = serde_json::json!({"s1": ["plain", {"prompt": "p1", "text": "named"}, {"prompt": "p2", "text": "another"}]});
    assert_eq!(on_disk, expected);
    assert_eq!(take(&store, "s1"), texts(&["plain", "named", "another"]));
}

#[test]
fn a_returned_file_from_before_ids_were_noted_still_loads() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    write(store.path(), r#"{"s1": ["one"]}"#);
    assert!(store.given_back(&sid("s1")).unwrap_or_else(|e| panic!("{e}")).is_empty());
    assert_eq!(take(&store, "s1"), texts(&["one"]));
}

fn noted(store: &ReturnedStore, s: &str) -> Vec<PromptId> {
    store.given_back(&sid(s)).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn the_rune_named_ids_are_read_until_the_first_write_moves_them_for_good() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    let (path, rune) = (dir.path().join("returned-prompts.json"), dir.path().join("returned-prompts.rune.json"));
    write(&rune, r#"{"s1": ["p1"], "s2": ["q1"]}"#);
    assert_eq!(noted(&store, "s1"), ids(&["p1"]), "the Rune-named file carries over");
    assert_eq!(data_files(dir.path()), ["returned-prompts.rune.json"], "a read writes nothing");

    store.give_back([(sid("s1"), ids(&["p2"]))]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(data_files(dir.path()), ["returned-prompts.json"], "the write lands in returned-prompts.json and the old file goes");
    assert_eq!((noted(&store, "s1"), noted(&store, "s2")), (ids(&["p1", "p2"]), ids(&["q1"])));

    for broken in ["nope", "{}"] {
        write(&path, broken);
        assert!(noted(&store, "s2").is_empty(), "{broken:?} after the move never brings the old ids back");
    }
}

#[test]
fn forgetting_the_last_rune_named_id_leaves_no_file_to_bring_it_back() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    write(&dir.path().join("returned-prompts.rune.json"), r#"{"s1": ["p1"]}"#);
    store.forget_given_back(&sid("s1"), &ids(&["p1"])).unwrap_or_else(|e| panic!("{e}"));
    assert!(data_files(dir.path()).is_empty(), "{:?}", data_files(dir.path()));
    assert!(noted(&store, "s1").is_empty());
}

#[test]
fn a_malformed_rune_named_file_is_set_aside_before_a_write_replaces_it() {
    let dir = temp();
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    write(&dir.path().join("returned-prompts.rune.json"), "not json");
    assert!(noted(&store, "s1").is_empty());
    store.give_back([(sid("s1"), ids(&["p1"]))]).unwrap_or_else(|e| panic!("{e}"));
    let names = data_files(dir.path());
    assert!(names.iter().any(|n| n.starts_with("returned-prompts.rune.json.") && n.ends_with(".broken")), "{names:?}");
    assert!(!names.contains(&"returned-prompts.rune.json".to_owned()), "{names:?}");
    assert_eq!(noted(&store, "s1"), ids(&["p1"]));
}

#[test]
fn concurrent_shims_preserve_deliveries_and_given_back_ids() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};

    const WORKER: &str = "CCM_TEST_RETURNED_WRITER";
    const COUNT: usize = 16;
    if let Ok(worker) = std::env::var(WORKER) {
        let store = ReturnedStore::new(std::env::current_dir()?.join("returned.json"));
        let session = sid(&worker);
        std::io::stdin().read_exact(&mut [0])?;
        for n in 0..COUNT {
            let id = PromptId(format!("{worker}-{n}"));
            store.keep_all([(session.clone(), vec![(Some(id.clone()), ReturnedPrompt::from(id.0.clone()))])])?;
            store.give_back([(session.clone(), vec![id.clone()])])?;
            if n % 2 == 0 {
                store.acknowledge(&session, std::slice::from_ref(&id))?;
                store.forget_given_back(&session, &[id])?;
            }
        }
        return Ok(());
    }

    let dir = temp();
    let mut writers = vec![];
    for worker in ["a", "b", "c", "d"] {
        let child = Command::new(std::env::current_exe()?)
            .args(["--exact", std::thread::current().name().ok_or("missing test name")?])
            .current_dir(dir.path())
            .env(WORKER, worker)
            .stdin(Stdio::piped())
            .spawn()?;
        writers.push((worker, child));
    }
    for (_, child) in &mut writers {
        child.stdin.take().ok_or("missing start pipe")?.write_all(&[1])?;
    }
    for (_, child) in &mut writers {
        assert!(child.wait()?.success());
    }
    let store = ReturnedStore::new(dir.path().join("returned.json"));
    for (worker, _) in writers {
        let expected: Vec<_> = (1..COUNT).step_by(2).map(|n| PromptId(format!("{worker}-{n}"))).collect();
        let offered: Vec<_> = store.delivery(&sid(worker))?.into_iter().map(|(id, _)| id).collect();
        assert_eq!(offered, expected, "lock returned.json across processes from read through replacement");
        assert_eq!(store.given_back(&sid(worker))?, expected, "the prompts sidecar needs the same cross-process lock");
    }
    Ok(())
}
