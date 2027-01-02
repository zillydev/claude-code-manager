//! `pending.json`: prompts written ahead per session and dropped once taken, following a rekey, and at a restart those
//! a dead process left moved into `returned.json` (an app crash), their ids noted as handed back, while a live one's
//! stay.

use ccm_core::persist::{ComposerStore, PendingStore, ReturnedStore};
use ccm_domain::backend::chat::{PromptId, returned_texts};
use ccm_domain::backend::composer::folder_key;

use super::{make_unreadable, names_in, read, temp, write};
use crate::sid;

fn p(id: &str) -> PromptId {
    PromptId(id.into())
}

fn pend(store: &PendingStore, session: &str, added: &[(&str, &str)], removed: &[&str]) {
    let added: Vec<(PromptId, String)> = added.iter().map(|(id, text)| (p(id), (*text).to_owned())).collect();
    let removed: Vec<PromptId> = removed.iter().map(|id| p(id)).collect();
    store.update(&sid(session), &added, None, &removed).unwrap_or_else(|e| panic!("{e}"));
}

/// `store`'s recovery at a restart, into `returned.json` and `composer.json` beside it.
fn try_recover(store: &PendingStore) -> std::io::Result<usize> {
    let dir = store.path().parent().unwrap_or_else(|| panic!("no dir"));
    let (returned, composer) = (ReturnedStore::new(dir.join("returned.json")), ComposerStore::new(dir.join("composer.json")));
    store.recover(&returned, &composer, 0)
}

fn recover(store: &PendingStore) -> usize {
    try_recover(store).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn prompts_are_written_ahead_dropped_once_taken_and_follow_a_rekey() {
    let dir = temp();
    let store = PendingStore::new(dir.path().join("pending.json"));
    pend(&store, "s1", &[("p1", "first"), ("p2", "second")], &[]);
    let read_back = store.read().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(read_back[&sid("s1")], [(p("p1"), "first".to_owned()), (p("p2"), "second".to_owned())]);
    assert!(read(store.path()).contains(&format!("\"pid\": {}", std::process::id())), "each entry names its writer");
    pend(&store, "s1", &[], &["p1"]);
    store.rekey(&sid("s1"), &sid("s2")).unwrap_or_else(|e| panic!("{e}"));
    let read_back = store.read().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(read_back.keys().collect::<Vec<_>>(), [&sid("s2")]);
    assert_eq!(read_back[&sid("s2")], [(p("p2"), "second".to_owned())]);
    pend(&store, "s2", &[], &["p2"]);
    assert!(!store.path().exists(), "the file goes once nothing is pending");
}

#[test]
fn a_restart_hands_a_crashed_runs_prompts_back_and_leaves_a_live_ones() {
    let dir = temp();
    let path = dir.path().join("pending.json");
    // pid 1 is launchd: alive, never this process.
    let crashed = r#"{
        "s1": [{"prompt": "p1", "text": "queued one", "pid": 999999999}, {"prompt": "p2", "text": "queued two", "pid": 999999999}],
        "s2": [{"prompt": "p3", "text": "still sending", "pid": 1}]
    }"#;
    write(&path, crashed);
    let returned = ReturnedStore::new(dir.path().join("returned.json"));
    let store = PendingStore::new(&path);
    assert_eq!(recover(&store), 2);
    assert_eq!(returned_texts(&returned.take(&sid("s1")).unwrap_or_else(|e| panic!("{e}"))), ["queued one", "queued two"]);
    let given = |s: &str| returned.given_back(&sid(s)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(given("s1"), [p("p1"), p("p2")], "the next host is told which prompts went back to the box");
    assert!(given("s2").is_empty());
    let left = store.read().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(left.keys().collect::<Vec<_>>(), [&sid("s2")], "a running process's prompt is its own");
    assert_eq!(recover(&store), 0, "a second start finds nothing more");
}

#[test]
fn a_reused_pid_and_no_pid_count_as_a_crashed_run() {
    // kill(0, 0) asks about this process's own group, which always answers.
    for pid in [std::process::id(), 0] {
        let dir = temp();
        let path = dir.path().join("pending.json");
        write(&path, &format!(r#"{{"s1": [{{"prompt": "p1", "text": "mine?", "pid": {pid}}}]}}"#));
        assert_eq!(recover(&PendingStore::new(&path)), 1, "pid {pid}");
        assert!(!path.exists());
    }
}

#[test]
fn a_live_pid_that_started_at_another_time_is_a_reused_one() {
    let dir = temp();
    let path = dir.path().join("pending.json");
    let parent = std::os::unix::process::parent_id();
    let started = ccm_core::process::process_started(i32::try_from(parent).unwrap_or(1)).unwrap_or_else(|| panic!("no start time"));
    let entries = format!(
        r#"{{"s1": [{{"prompt": "p1", "text": "an old run's", "pid": {parent}, "started": {}}}],
            "s2": [{{"prompt": "p2", "text": "the live run's", "pid": {parent}, "started": {started}}}]}}"#,
        started + 1
    );
    write(&path, &entries);
    let store = PendingStore::new(&path);
    assert_eq!(recover(&store), 1);
    assert_eq!(store.read().unwrap_or_else(|e| panic!("{e}")).keys().collect::<Vec<_>>(), [&sid("s2")]);
    pend(&store, "s3", &[("p3", "mine")], &[]);
    let own = ccm_core::process::process_started(i32::try_from(std::process::id()).unwrap_or(1));
    assert!(read(&path).contains(&format!("\"started\": {}", own.unwrap_or_default())), "each entry names its writer's start");
}

#[test]
fn a_crashed_new_sessions_prompts_go_to_its_folders_start_screen() {
    let dir = temp();
    let path = dir.path().join("pending.json");
    let store = PendingStore::new(&path);
    let composer = ComposerStore::new(dir.path().join("composer.json"));
    composer
        .apply(
            ccm_domain::backend::ComposerCommand::SetDraft { key: folder_key("/work"), text: "half typed".into(), attachments: Vec::new() },
            0,
        )
        .unwrap_or_else(|e| panic!("{e}"));
    let added = [(p("p1"), "the first prompt".to_owned())];
    store.update(&sid("minted"), &added, Some("/work"), &[]).unwrap_or_else(|e| panic!("{e}"));
    // The writer is gone by the time the next run starts.
    let crashed = read(&path).replace(&format!("\"pid\": {}", std::process::id()), "\"pid\": 999999999");
    write(&path, &crashed);
    assert_eq!(recover(&store), 1);
    let doc = composer.load(0).unwrap_or_else(|e| panic!("{e}")).doc;
    assert_eq!(doc.draft(&folder_key("/work")), "the first prompt\n\nhalf typed");
    let returned = ReturnedStore::new(dir.path().join("returned.json"));
    assert!(returned.take(&sid("minted")).unwrap_or_else(|e| panic!("{e}")).is_empty(), "never under an id no list shows");
    assert!(returned.given_back(&sid("minted")).unwrap_or_else(|e| panic!("{e}")).is_empty(), "nor noted: no CLI holds it");
    assert!(!dir.path().join("returned-prompts.json").exists(), "{:?}", names_in(dir.path()));
}

#[test]
fn a_write_waits_for_another_process_holding_the_file() {
    use std::os::fd::AsRawFd;
    let dir = temp();
    let path = dir.path().join("pending.json");
    let other = std::fs::File::create(dir.path().join("pending.json.lock")).unwrap_or_else(|e| panic!("{e}"));
    // SAFETY: flock(2) on a descriptor the test owns; another open file description stands in for another process.
    assert_eq!(unsafe { libc::flock(other.as_raw_fd(), libc::LOCK_EX) }, 0);
    let store = PendingStore::new(&path);
    let (done, wrote) = std::sync::mpsc::channel();
    let writer = std::thread::spawn(move || {
        pend(&store, "s1", &[("p1", "mine")], &[]);
        done.send(()).ok();
    });
    assert!(wrote.recv_timeout(std::time::Duration::from_millis(200)).is_err(), "it wrote while the other held the lock");
    drop(other);
    wrote.recv().unwrap_or_else(|e| panic!("{e}"));
    writer.join().unwrap_or_else(|_| panic!("the writer panicked"));
    assert!(read(&path).contains("mine"));
}

#[test]
fn a_malformed_file_is_set_aside() {
    let dir = temp();
    let path = dir.path().join("pending.json");
    write(&path, "[1, 2");
    let store = PendingStore::new(&path);
    assert_eq!(recover(&store), 0);
    assert!(names_in(dir.path()).iter().any(|n| n.starts_with("pending.json.") && n.ends_with(".broken")));
    pend(&store, "s1", &[("p1", "after")], &[]);
    assert_eq!(store.read().unwrap_or_else(|e| panic!("{e}"))[&sid("s1")].len(), 1);
}

/// What a run that crashed left pending: two prompts of a listed session and a new session's in `/work`, whose start
/// screen holds a half-typed draft; beside a live run's prompt (pid 1), so recovery rewrites `pending.json`.
fn crashed_run(dir: &std::path::Path) -> PendingStore {
    let crashed = r#"{
        "s1": [{"prompt": "p1", "text": "first", "pid": 999999999}, {"prompt": "p2", "text": "second", "pid": 999999999}],
        "minted": [{"prompt": "p3", "text": "the new one", "pid": 999999999, "folder": "/work"}],
        "live": [{"prompt": "p4", "text": "still sending", "pid": 1}]
    }"#;
    write(&dir.join("pending.json"), crashed);
    let composer = ComposerStore::new(dir.join("composer.json"));
    let half =
        ccm_domain::backend::ComposerCommand::SetDraft { key: folder_key("/work"), text: "half typed".into(), attachments: Vec::new() };
    composer.apply(half, 0).unwrap_or_else(|e| panic!("{e}"));
    PendingStore::new(dir.join("pending.json"))
}

/// Every prompt `crashed_run`'s crashed run left is back exactly once, and only the live run's is pending.
fn assert_back_once(dir: &std::path::Path, cut: &str) {
    let returned = ReturnedStore::new(dir.join("returned.json"));
    assert_eq!(returned_texts(&returned.take(&sid("s1")).unwrap_or_else(|e| panic!("{e}"))), ["first", "second"], "cut before {cut}");
    let given = |s: &str| returned.given_back(&sid(s)).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((given("s1"), given("minted")), (vec![p("p1"), p("p2")], Vec::new()), "cut before {cut}");
    let doc = ComposerStore::new(dir.join("composer.json")).load(0).unwrap_or_else(|e| panic!("{e}")).doc;
    assert_eq!(doc.draft(&folder_key("/work")), "the new one\n\nhalf typed", "cut before {cut}");
    let left = PendingStore::new(dir.join("pending.json")).read().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(left.keys().collect::<Vec<_>>(), [&sid("live")], "cut before {cut}");
}

/// The files recovery writes, in order. A directory where a file's write-ahead temp goes fails that write the way a
/// crash right before it would leave things: every earlier write done, none after.
const RECOVERY_WRITES: [&str; 4] = ["returned.json", "returned-prompts.json", "composer.json", "pending.json"];

#[test]
fn a_recovery_cut_short_before_any_write_and_run_again_hands_each_prompt_back_exactly_once() {
    for cut in RECOVERY_WRITES {
        let dir = temp();
        let store = crashed_run(dir.path());
        let blocked = dir.path().join(format!("{cut}.{}.tmp", std::process::id()));
        std::fs::create_dir(&blocked).unwrap_or_else(|e| panic!("{e}"));
        assert!(try_recover(&store).is_err(), "the write of {cut} failed");
        std::fs::remove_dir(&blocked).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(recover(&store), 3, "the next start recovers what is still pending (cut before {cut})");
        assert_eq!(recover(&store), 0, "and the one after finds nothing (cut before {cut})");
        assert_back_once(dir.path(), cut);
    }
}

#[test]
fn a_legacy_ids_file_that_will_not_go_holds_up_no_recovery() {
    let dir = temp();
    let store = crashed_run(dir.path());
    write(&dir.path().join("returned-prompts.json"), "{}");
    // A directory under the legacy name: its unlink fails.
    let legacy = dir.path().join("returned-prompts.rune.json");
    std::fs::create_dir(&legacy).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(recover(&store), 3);
    assert_back_once(dir.path(), "nothing");
    assert!(legacy.is_dir(), "left for a later write to try again");
}

#[test]
fn an_unreadable_legacy_ids_file_holds_up_no_recovery() {
    for unreadable in ["a file this process may not read", "a directory"] {
        let dir = temp();
        let store = crashed_run(dir.path());
        let legacy = dir.path().join("returned-prompts.rune.json");
        if unreadable == "a directory" {
            std::fs::create_dir(&legacy).unwrap_or_else(|e| panic!("{e}"));
        } else {
            write(&legacy, r#"{"s0": ["old"]}"#);
            make_unreadable(&legacy);
        }
        assert_eq!(try_recover(&store).unwrap_or_else(|e| panic!("{unreadable}: {e}")), 3, "{unreadable}");
        assert_back_once(dir.path(), unreadable);
    }
}
