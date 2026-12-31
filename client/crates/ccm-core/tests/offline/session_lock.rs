//! `session_lock`: one live CLI per session across processes. A second take refuses and names the holder; a holder that
//! lets go, or whose process dies (a real SIGKILL of another process holding the flock), frees the session at once; a
//! file left behind by a dead holder is simply re-taken; a rekey moves the lock to the CLI's own id.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use ccm_core::session_lock::{Holder, LockDir, LockError};

fn dir(owner: &str) -> (tempfile::TempDir, LockDir) {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let locks = LockDir { dir: tmp.path().join("locks"), owner: owner.into() };
    (tmp, locks)
}

fn pid() -> i32 {
    i32::try_from(std::process::id()).unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn a_second_take_is_refused_naming_the_holder_until_the_first_lets_go() {
    let (_tmp, app) = dir("Claude Code Manager");
    let daemon = LockDir { owner: "the ccm session daemon".into(), ..app.clone() };
    let held = app.acquire("s1").unwrap_or_else(|e| panic!("first take: {e}"));
    let holder = Holder { pid: pid(), owner: "Claude Code Manager".into() };
    match daemon.acquire("s1") {
        Err(LockError::Held { session, holder: Some(h) }) => assert_eq!((session.as_str(), h), ("s1", holder.clone())),
        other => panic!("want a refusal naming the app, got {other:?}"),
    }
    assert_eq!(daemon.holder("s1"), Some(holder));
    assert!(daemon.acquire("s2").is_ok(), "another session is free");
    let path = held.path().to_path_buf();
    drop(held);
    assert!(!path.exists(), "a holder letting go removes its file");
    assert_eq!(daemon.holder("s1"), None);
    assert!(daemon.acquire("s1").is_ok(), "free once the first let go");
}

#[test]
fn a_lock_whose_process_was_killed_is_free_at_once() {
    let (_tmp, locks) = dir("the ccm session daemon");
    std::fs::create_dir_all(&locks.dir).unwrap_or_else(|e| panic!("{e}"));
    let path = locks.path("s1");
    // Another process holding the flock as a live host would, which then dies without any teardown.
    let script = "import fcntl,sys\nf=open(sys.argv[1],'a+')\nfcntl.flock(f,fcntl.LOCK_EX)\nf.write('%d other\\n'%__import__('os').getpid());f.flush()\nprint('held',flush=True)\nsys.stdin.read()";
    let mut child = Command::new("/usr/bin/python3")
        .args(["-I", "-c", script])
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("python3: {e}"));
    let mut line = String::new();
    let out = child.stdout.take().unwrap_or_else(|| panic!("stdout"));
    BufReader::new(out).read_line(&mut line).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(line.trim(), "held");
    let other = i32::try_from(child.id()).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        matches!(locks.acquire("s1"), Err(LockError::Held { holder: Some(Holder { pid, .. }), .. }) if pid == other),
        "a live holder in another process refuses"
    );
    child.kill().unwrap_or_else(|e| panic!("{e}"));
    child.wait().unwrap_or_else(|e| panic!("{e}"));
    let taken = locks.acquire("s1").unwrap_or_else(|e| panic!("the dead holder's lock is free: {e}"));
    assert_eq!(locks.holder("s1"), Some(Holder { pid: pid(), owner: "the ccm session daemon".into() }));
    drop(taken);
}

#[test]
fn a_file_left_by_a_dead_holder_is_retaken() {
    let (_tmp, locks) = dir("the ccm session daemon");
    std::fs::create_dir_all(&locks.dir).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(locks.path("s1"), "999999 a crashed app\n").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(locks.holder("s1"), None, "nothing holds the flock, whatever the file says");
    let _held = locks.acquire("s1").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(locks.holder("s1").map(|h| h.pid), Some(pid()));
}

/// The folder was deleted under the first holder and made again for the next, which locks another file at the same path.
#[test]
fn a_holder_whose_folder_was_replaced_leaves_the_next_holders_file() {
    let (_tmp, locks) = dir("the ccm session daemon");
    let take = || locks.acquire("s1").unwrap_or_else(|e| panic!("{e}"));
    let first = take();
    std::fs::remove_dir_all(&locks.dir).unwrap_or_else(|e| panic!("{e}"));
    let second = take();
    drop(first);
    assert!(second.path().exists(), "the second holder's file was removed");
    assert!(matches!(locks.acquire("s1"), Err(LockError::Held { .. })), "a third would run beside the second");
    drop(second);
    assert!(!locks.path("s1").exists());
}

#[test]
fn a_rekey_moves_the_lock_to_the_new_id() {
    let (_tmp, locks) = dir("Claude Code Manager");
    let held = locks.acquire("minted").unwrap_or_else(|e| panic!("{e}"));
    let moved = held.rekey(&locks, "native").unwrap_or_else(|(_, e)| panic!("{e}"));
    assert_eq!((locks.holder("minted"), locks.holder("native").map(|h| h.pid)), (None, Some(pid())));
    let blocker = locks.acquire("other").unwrap_or_else(|e| panic!("{e}"));
    let kept = moved.rekey(&locks, "other");
    assert!(kept.is_err(), "a taken id refuses the move");
    assert!(locks.holder("native").is_some(), "and the lock it had is kept");
    drop((blocker, kept));
}
