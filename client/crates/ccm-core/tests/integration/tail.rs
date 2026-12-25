//! An `agy -p` run ccm does not host, tailed as a window's view tails it (`store::watcher::watch_agy_session`). agy holds
//! its WAL open, so FSEvents reports none of the database's writes; the watcher polls the WAL, and the export under
//! `brain/<id>/.system_generated/logs/` (written with the step after) wakes it too. Every step agy writes while its turn
//! runs wakes the view within `WAKE_LAG` of landing.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ccm_core::agy::steps::steps_after;
use ccm_domain::Provider;
use claude_code_manager_core::store::watcher::watch_agy_session;

use crate::live_sandbox::{Sandbox, record};

const TOKEN: &str = "ccm-live-agy-tail";
/// Long enough that the steps written before the command runs are well before agy's exit.
const SLEEP_S: u32 = 8;
const TURN: Duration = Duration::from_secs(180);
const POLL: Duration = Duration::from_millis(100);
/// A step this close to agy's exit is woken by the exit's close anyway.
const EXIT_SLACK: Duration = Duration::from_secs(2);
/// The WAL poll's period and this test's own poll, with room for a loaded machine.
const WAKE_LAG: Duration = Duration::from_millis(1500);

/// The one conversation database under `conversations`, once agy made it.
fn database(conversations: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(conversations).ok()?;
    entries.filter_map(Result::ok).map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "db"))
}

pub fn print_session_wakes_its_tail_mid_turn() {
    let sandbox = Sandbox::new();
    let cwd = sandbox.workdir(Provider::Agy, "print tail");
    let prompt =
        format!("Use your run_command tool to run exactly this command: sleep {SLEEP_S} && echo {TOKEN}. Then reply with exactly: done");
    let mut agy = Command::new("agy")
        .args(["--model", "gemini-4-carbon-low", "-p", &prompt, "--dangerously-skip-permissions"])
        .current_dir(&cwd)
        .env("HOME", &sandbox.agy_home)
        .env(ccm_core::agy::FORCE_FILE_TOKEN_STORAGE_ENV, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .unwrap_or_else(|e| panic!("agy: {e}"));
    record("groups", &[agy.id().to_string()]);
    let start = Instant::now();
    let conversations = sandbox.agy_store().join("conversations");
    let made = ccm_core::timing::poll_until(TURN, || database(&conversations).is_some() || !matches!(agy.try_wait(), Ok(None)));
    let db = database(&conversations).filter(|_| made);
    let db = db.unwrap_or_else(|| panic!("agy made no conversation database in {}", conversations.display()));
    let id = db.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    record("sessions", &[id]);
    let (tx, wakes) = mpsc::channel();
    let (_watcher, mut logs) = watch_agy_session(&db, tx).unwrap_or_else(|e| panic!("watch {}: {e}", db.display()));
    let watched = start.elapsed();

    // When each wake came, and when each new step was first seen (with the poll before it, the earliest it landed). The
    // steps there when the watch began are the view's opening read.
    let (mut woke, mut landed) = (Vec::new(), Vec::new());
    let (mut steps, mut polled) = (steps_after(&db, None).map_or(0, |s| s.len()), watched);
    let exited = loop {
        if let Ok(()) = wakes.recv_timeout(POLL) {
            woke.push(start.elapsed());
            logs.watch();
        }
        let now = start.elapsed();
        let count = steps_after(&db, None).map_or(steps, |s| s.len());
        if count > steps {
            landed.push((polled, now, count));
            steps = count;
        }
        polled = now;
        if agy.try_wait().unwrap().is_some() {
            break start.elapsed();
        }
        assert!(now < TURN, "agy's turn ran past {TURN:?}");
    };
    // agy leaves work it started (a run_command's shell) in its group: it goes with the test.
    let group = agy.id();
    let left = Command::new("ps").args(["-o", "pid=,command=", "-g", &group.to_string()]).output().map(|o| o.stdout).unwrap_or_default();
    eprintln!("live: agy -p left in its group: {:?}", String::from_utf8_lossy(&left).trim());
    let _ = Command::new("kill").args(["-KILL", "--", &format!("-{group}")]).status();
    let out = agy.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    eprintln!("live: agy -p exited {:?} at {exited:?}; watched from {watched:?}; steps landed {landed:?}; wakes {woke:?}", out.status);
    assert!(out.status.success() && stdout.contains("done"), "agy -p failed: {stdout}\n{}", String::from_utf8_lossy(&out.stderr));
    let brain = db.parent().and_then(Path::parent).map(|root| root.join("brain").join(db.file_stem().unwrap_or_default()));
    eprintln!("live: agy -p wrote under brain/<id>: {:?}", brain.as_deref().map(files_under).unwrap_or_default());

    // Steps that landed while agy ran on (not in its last moments, which its exit's close reports anyway).
    let mid_turn: Vec<_> = landed.iter().filter(|(_, seen, _)| *seen + EXIT_SLACK < exited).collect();
    assert!(!mid_turn.is_empty(), "no step landed mid-turn to check: {landed:?}");
    for (after, seen, count) in mid_turn {
        let wake = woke.iter().find(|w| *w >= after && **w <= *seen + WAKE_LAG);
        let wake = wake.unwrap_or_else(|| panic!("step {count} landed by {seen:?} and no wake came within {WAKE_LAG:?}: {woke:?}"));
        eprintln!("live: step {count} landed by {seen:?}, woke the tail at {wake:?}");
    }
}

/// Every file under `dir`, relative to it.
fn files_under(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let path = e.path();
            if path.is_dir() {
                todo.push(path);
            } else if let Ok(rel) = path.strip_prefix(dir) {
                out.push(rel.display().to_string());
            }
        }
    }
    out.sort();
    out
}
