//! `ChildGroup`: a CLI's whole process group ends on terminate, on drop, when the CLI exits by itself and when the app
//! dies without running any teardown (the lifeline closes). Children here are short `sh` scripts; nothing waits on a
//! clock except the group's own exit.

use std::process::Command;
use std::sync::mpsc;

use ccm_core::process::{ChildGroup, Spawned, group_alive, wait_group_gone};

use crate::NEVER;

/// `sh` that starts a grandchild in the same group, prints its pid, then waits for input forever.
fn tree() -> Command {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "sh -c 'read _' </dev/null >/dev/null & echo $!; read _"]);
    command
}

fn spawn(command: Command) -> (Spawned, mpsc::Receiver<i32>) {
    let (tx, rx) = mpsc::channel();
    let spawned = ChildGroup::spawn(command, move |status| {
        tx.send(status.code().unwrap_or(-1)).ok();
    })
    .unwrap_or_else(|e| panic!("spawn: {e}"));
    (spawned, rx)
}

/// Killed members are reaped by launchd a moment after their leader; a passing run waits milliseconds.
fn assert_group_gone(pgid: i32) {
    assert!(wait_group_gone(pgid, NEVER), "process group {pgid} still has members");
}

#[test]
fn terminate_ends_the_cli_and_everything_in_its_group() {
    let (spawned, exited) = spawn(tree());
    let pgid = spawned.group.pgid();
    assert!(group_alive(pgid));
    assert!(spawned.group.terminate().is_some(), "the group exited within the grace");
    assert!(exited.recv_timeout(NEVER).is_ok(), "on_exit ran");
    assert_group_gone(pgid);
}

#[test]
fn dropping_the_group_kills_it() {
    let (spawned, exited) = spawn(tree());
    let pgid = spawned.group.pgid();
    drop(spawned);
    assert!(exited.recv_timeout(NEVER).is_ok(), "on_exit ran after the drop");
    assert_group_gone(pgid);
}

#[test]
fn a_cli_that_exits_by_itself_takes_its_leftover_tools_with_it() {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "sh -c 'read _' </dev/null >/dev/null & exit 7"]);
    let (spawned, exited) = spawn(command);
    assert_eq!(exited.recv_timeout(NEVER).ok(), Some(7));
    assert_group_gone(spawned.group.pgid());
}

#[test]
fn the_group_dies_with_the_app_even_without_teardown() {
    let (mut spawned, exited) = spawn(tree());
    let pgid = spawned.group.pgid();
    // As if the app were SIGKILLed: no terminate, no drop; only the kernel closing our end of the lifeline.
    spawned.group.sever_lifeline();
    assert!(exited.recv_timeout(NEVER).is_ok(), "the watchdog killed the group");
    assert_group_gone(pgid);
    std::mem::forget(spawned.group);
}

#[test]
fn the_group_dies_with_the_app_even_mid_grace() {
    use std::io::BufRead;
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "trap '' TERM; echo ready; read _"]);
    let (mut spawned, exited) = spawn(command);
    let pgid = spawned.group.pgid();
    let mut ready = String::new();
    std::io::BufReader::new(&mut spawned.stdout).read_line(&mut ready).unwrap_or_else(|e| panic!("ready: {e}"));
    assert_eq!(ready, "ready\n", "the CLI ignores SIGTERM before the group gets one");
    // `terminate`'s first step, then the app dies before its SIGKILL: only the watchdog is left to end the group.
    // SAFETY: kill(2) with a negative pid signals a process group; it reads no memory of ours.
    assert_eq!(unsafe { libc::kill(-pgid, libc::SIGTERM) }, 0);
    spawned.group.sever_lifeline();
    assert!(exited.recv_timeout(NEVER).is_ok(), "the watchdog outlived the group's SIGTERM and killed the group");
    assert_group_gone(pgid);
    std::mem::forget(spawned.group);
}

/// When the app dies, the group gets SIGTERM first: a CLI that cleans up on it (Codex reaps the shells it started in
/// process groups of their own) runs its handler and exits as it chooses.
#[test]
fn a_dying_app_gives_the_cli_its_sigterm_before_the_kill() {
    use std::io::BufRead;
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let marker = dir.path().join("termed");
    let mut command = Command::new("/bin/sh");
    let script = format!("trap 'echo termed > \"{}\"; exit 3' TERM; echo ready; sleep 600 & wait", marker.display());
    command.args(["-c", &script]);
    let (mut spawned, exited) = spawn(command);
    let pgid = spawned.group.pgid();
    let mut ready = String::new();
    std::io::BufReader::new(&mut spawned.stdout).read_line(&mut ready).unwrap_or_else(|e| panic!("ready: {e}"));
    spawned.group.sever_lifeline();
    assert_eq!(exited.recv_timeout(NEVER).ok(), Some(3), "the CLI's own SIGTERM handler ended it");
    assert!(marker.exists(), "the handler ran");
    assert_group_gone(pgid);
    std::mem::forget(spawned.group);
}

/// A CLI that ignores SIGTERM still ends once the grace passes.
#[test]
fn a_dying_app_kills_a_cli_that_ignores_sigterm_after_the_grace() {
    use std::io::BufRead;
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "trap '' TERM; echo ready; read _"]);
    let (mut spawned, exited) = spawn(command);
    let pgid = spawned.group.pgid();
    let mut ready = String::new();
    std::io::BufReader::new(&mut spawned.stdout).read_line(&mut ready).unwrap_or_else(|e| panic!("ready: {e}"));
    let severed = std::time::Instant::now();
    spawned.group.sever_lifeline();
    assert_eq!(exited.recv_timeout(NEVER).ok(), Some(-1), "killed, not exited");
    assert!(severed.elapsed() >= ccm_core::timing::WATCHDOG_GRACE, "it had the grace first: {:?}", severed.elapsed());
    assert_group_gone(pgid);
    std::mem::forget(spawned.group);
}
