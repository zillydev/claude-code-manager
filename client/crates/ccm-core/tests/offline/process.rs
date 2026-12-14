//! `ChildGroup`: a CLI's whole process group ends on terminate, on drop, when the CLI exits by itself and when the app
//! dies without running any teardown (the lifeline closes), down to a real SIGKILL of a separate app process whose
//! pending prompt the next start then hands back once. Children here are short `sh` scripts; nothing waits on a clock
//! except the group's own exit.

use std::process::Command;
use std::sync::mpsc;

use ccm_core::process::{ChildGroup, Spawned, group_alive, wait_group_gone};

use crate::NEVER;

// The grandchild announces itself and blocks on the CLI's open stdin so it stays alive for sampling.
fn tree() -> Command {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "sh -c 'echo $$; read _'; read _"]);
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

/// Set on the copy of this binary that plays the app in `a_killed_app_takes_its_cli_group_with_it_and_the_next_start_returns_its_prompt_once`:
/// the sandbox its config dir is.
const KILLED_APP_SANDBOX: &str = "CCM_TEST_KILLED_APP_SANDBOX";
/// What the app copy prints once its prompt is written ahead and its CLI runs, after libtest's `test <name> ... `: then
/// the pgid, the CLI's pid, the tool's.
const KILLED_APP_READY: &str = "killed-app-ready";

/// The app half of the binary-kill test, which runs it as another process (`--ignored --exact`); a no-op anywhere else.
/// It writes a prompt ahead as a send does, starts a CLI that left a tool running in its group, says the pids, and waits
/// to be killed. Should the test go first, its stdin closes and it returns, its CLI's watchdog ending the group.
#[test]
#[ignore = "the app half of the binary-kill test, which runs it"]
fn killed_app() {
    use std::io::BufRead;
    let Some(sandbox) = std::env::var_os(KILLED_APP_SANDBOX) else { return };
    let pending = ccm_core::persist::PendingStore::new(std::path::Path::new(&sandbox).join("pending.json"));
    let prompt = (ccm_domain::backend::chat::PromptId("p1".into()), "sent as it died".to_owned());
    pending.update(&crate::sid("s1"), &[prompt], None, &[]).unwrap_or_else(|e| panic!("{e}"));
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "sleep 600 & echo $!; wait"]);
    let (mut spawned, _) = spawn(command);
    let mut tool = String::new();
    std::io::BufReader::new(&mut spawned.stdout).read_line(&mut tool).unwrap_or_else(|e| panic!("tool: {e}"));
    println!("{KILLED_APP_READY} {} {} {}", spawned.group.pgid(), spawned.group.pid(), tool.trim());
    std::io::Read::read_to_end(&mut std::io::stdin(), &mut Vec::new()).ok();
}

/// The app copy, killed and reaped however the test ends, and the CLI group it said it runs, killed too until the test
/// saw it gone (a pgid is never signalled after, when another group may have it).
struct KilledApp {
    app: std::process::Child,
    group: Option<i32>,
}

impl Drop for KilledApp {
    fn drop(&mut self) {
        self.app.kill().ok();
        self.app.wait().ok();
        if let Some(pgid) = self.group {
            // SAFETY: kill(2) with a negative pid signals a process group; it reads no memory of ours.
            unsafe { libc::kill(-pgid, libc::SIGKILL) };
        }
    }
}

#[test]
fn a_killed_app_takes_its_cli_group_with_it_and_the_next_start_returns_its_prompt_once() {
    use std::io::BufRead;
    let sandbox = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let exe = std::env::current_exe().unwrap_or_else(|e| panic!("{e}"));
    let app = Command::new(exe)
        .args(["--exact", "process::killed_app", "--ignored", "--nocapture", "--test-threads=1"])
        .env(KILLED_APP_SANDBOX, sandbox.path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("the app copy: {e}"));
    let mut app = KilledApp { app, group: None };
    let out = std::io::BufReader::new(app.app.stdout.take().unwrap_or_else(|| panic!("no stdout")));
    let (said, ready) = mpsc::channel();
    std::thread::spawn(move || {
        let pids = out.lines().map_while(Result::ok).find_map(|l| l.split_once(KILLED_APP_READY).map(|(_, pids)| pids.to_owned()));
        said.send(pids).ok();
    });
    let ready = ready.recv_timeout(NEVER).ok().flatten().unwrap_or_else(|| panic!("the app copy never said its CLI runs"));
    let pids: Vec<i32> = ready.split_whitespace().map(|p| p.parse().unwrap()).collect();
    let [pgid, cli, tool] = pids[..] else { panic!("{pids:?}") };
    app.group = Some(pgid);
    assert!(group_alive(pgid) && ccm_core::process::process_alive(tool), "the CLI and its tool run");

    app.app.kill().unwrap_or_else(|e| panic!("SIGKILL: {e}"));
    app.app.wait().unwrap_or_else(|e| panic!("{e}"));
    assert_group_gone(pgid);
    // launchd adopts and reaps them: one can still answer as a zombie just after the group reads as gone.
    for (what, pid) in [("watchdog", pgid), ("CLI", cli), ("tool", tool)] {
        let reaped = ccm_core::timing::poll_until(NEVER, || !ccm_core::process::process_alive(pid));
        assert!(reaped, "the {what} ({pid}) outlived the app");
    }
    app.group = None;

    let dir = sandbox.path();
    let pending = ccm_core::persist::PendingStore::new(dir.join("pending.json"));
    let returned = ccm_core::persist::ReturnedStore::new(dir.join("returned.json"));
    let composer = ccm_core::persist::ComposerStore::new(dir.join("composer.json"));
    assert_eq!(pending.recover(&returned, &composer, 0).unwrap_or_else(|e| panic!("{e}")), 1, "the next start hands it back");
    assert_eq!(pending.recover(&returned, &composer, 0).unwrap_or_else(|e| panic!("{e}")), 0, "and the one after finds nothing");
    assert_eq!(
        ccm_domain::backend::chat::returned_texts(&returned.take(&crate::sid("s1")).unwrap_or_else(|e| panic!("{e}"))),
        ["sent as it died"]
    );
    assert!(returned.take(&crate::sid("s1")).unwrap_or_else(|e| panic!("{e}")).is_empty(), "once");
}

#[cfg(target_os = "macos")]
#[test]
fn a_groups_footprint_counts_every_member() {
    let (spawned, _exited) = spawn(tree());
    let mut pid = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(spawned.stdout), &mut pid).unwrap_or_else(|e| panic!("{e}"));
    let grandchild: i32 = pid.trim().parse().unwrap_or_else(|e| panic!("{pid:?}: {e}"));
    let cli = i32::try_from(spawned.group.pid()).unwrap();
    assert_eq!(ccm_core::process::parent_pid(grandchild), Some(cli));
    let watchdog = ccm_core::process::phys_footprint(spawned.group.pgid()).expect("live watchdog");
    let leader = ccm_core::process::phys_footprint(cli).expect("live CLI");
    let one = ccm_core::process::phys_footprint(grandchild).expect("live grandchild");
    let group = spawned.group.footprint().expect("live group");
    assert!(
        group >= watchdog + leader + one && watchdog > 0 && leader > 0 && one > 0,
        "group {group} counts watchdog {watchdog}, leader {leader} and grandchild {one}"
    );
    assert!(spawned.group.terminate().is_some());
    assert_group_gone(spawned.group.pgid());
    assert_eq!(ccm_core::process::group_footprint(spawned.group.pgid()), None, "an empty group costs nothing");
}
