//! Headless runs of the real binary on the fake backend. Rune's `--script --snap --tree` renders
//! offscreen on the virtual clock, so there is no window, and nothing reads or writes the user's data:
//! each run gets its own HOME, Rune dirs root and Claude config folder under the test's temp folder.
//! `live` streams `--realtime` runs instead, on the fake or, for L4, on the agents' lanes alone.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Condvar, Mutex, PoisonError};

use serde_json::Value;

#[path = "../../../ccm-ui/tests/shared/elements.rs"]
mod shared;
// l3's dry run spawns the live walks on the fake and leaves the lanes' checks to l4.
#[allow(dead_code)]
pub mod live;
use shared::Element;
pub use shared::Elements;

const BIN: &str = env!("CARGO_BIN_EXE_ccm-app");

/// Set only by `client/scripts/window-sampler.sh`, which watches every run for windows.
pub const SAMPLED_ENV: &str = "CCM_WINDOW_SAMPLED";

pub struct Run {
    pub png: Vec<u8>,
    pub tree: Elements,
    pub stderr: String,
}

/// One headless run: `--fake-scenario=<scenario>`, an optional script from `tests/scripts/` read at the end or at its
/// mark `at`, a PNG unless `tree_only`, and the window's `--size` when not the opening one. `name` names the run's
/// folder and must be unique in the target.
pub struct Job<'a> {
    pub name: &'a str,
    pub scenario: &'a str,
    pub script: Option<&'a str>,
    pub tree_only: bool,
    pub size: Option<&'a str>,
    pub at: Option<&'a str>,
}

impl<'a> Job<'a> {
    /// `script` on `scenario`, its tree only.
    pub fn walk(name: &'a str, scenario: &'a str, script: &'a str) -> Job<'a> {
        Job { name, scenario, script: Some(script), tree_only: true, size: None, at: None }
    }

    /// `walk`, read at the script's mark `mark`.
    pub fn walk_at(name: &'a str, scenario: &'a str, script: &'a str, mark: &'a str) -> Job<'a> {
        Job { at: Some(mark), ..Job::walk(name, scenario, script) }
    }

    /// `script` on `scenario` at `size`, as a PNG and its tree.
    pub fn shot(name: &'a str, scenario: &'a str, script: &'a str, size: Option<&'a str>) -> Job<'a> {
        Job { name, scenario, script: Some(script), tree_only: false, size, at: None }
    }

    /// The first frame of `scenario` at `size` (`WxH` in points, or the opening size), as a PNG and its tree.
    pub fn snap(name: &'a str, scenario: &'a str, size: Option<&'a str>) -> Job<'a> {
        Job { name, scenario, script: None, tree_only: false, size, at: None }
    }
}

pub fn script(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts").join(name)
}

/// The one way a test runs the binary: `set` adds its arguments and environment, and the run holds
/// one of the target's slots. It is refused before anything spawns unless the window sampler is watching.
pub fn spawn(dir: &Path, set: impl FnOnce(&mut Command)) -> Output {
    assert!(
        std::env::var(SAMPLED_ENV).is_ok_and(|v| v == "1"),
        "run client/scripts/app-tests.sh: binary tests run only under the window sampler after the tooling checks"
    );
    let home = dir.join("home");
    std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("{}: {e}", home.display()));
    let mut command = Command::new(BIN);
    command
        // Rune's debug self-check then panics, naming the subtree, on paint a release build would have copied stale.
        .env("RUNE_PAINT_KEEP_STRICT", "1")
        .env("RUNE_PERF_WARN", "0")
        // Anything that still reached for an app folder or ~/.claude would land here, not in the user's.
        .env("HOME", &home)
        .env("RUNE_DIRS_ROOT", dir.join("dirs"))
        .env("CLAUDE_CONFIG_DIR", dir.join("claude"));
    set(&mut command);
    let _slot = Slot::take();
    command.output().unwrap_or_else(|e| panic!("{BIN}: {e}"))
}

/// Every run folder the target has claimed: its tests run at once, so two runs on one path would read
/// each other's files.
static CLAIMED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

pub fn claim(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("headless-{name}"));
    let fresh = CLAIMED.lock().unwrap_or_else(PoisonError::into_inner).insert(path.clone());
    assert!(fresh, "{}: another run in the l3 target uses this path; give each Job its own name", path.display());
    // A previous run's files would otherwise pass for this run's.
    if path.exists() {
        std::fs::remove_dir_all(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    }
    std::fs::create_dir_all(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    path
}

pub fn render(job: &Job) -> Run {
    let dir = claim(job.name);
    let (png, tree) = (dir.join("snap.png"), dir.join("tree.json"));
    let out = spawn(&dir, |command| {
        command.arg(format!("--fake-scenario={}", job.scenario));
        if let Some(name) = job.script {
            command.arg("--script").arg(script(name));
        }
        if !job.tree_only {
            command.arg("--snap").arg(&png);
        }
        if let Some(size) = job.size {
            command.arg("--size").arg(size);
        }
        if let Some(mark) = job.at {
            command.arg("--at").arg(format!("mark:{mark}"));
        }
        command.arg("--tree").arg(&tree);
    });
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{} run failed ({}): {stderr}", job.name, out.status);
    let read = |path: &Path| std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    if !job.tree_only {
        keep_snap(job.name, &png);
    }
    Run { png: if job.tree_only { Vec::new() } else { read(&png) }, tree: parse_tree(&String::from_utf8_lossy(&read(&tree))), stderr }
}

/// Under `CCM_WRITE_SNAPS=1`, a copy of run `name`'s picture in `$CARGO_TARGET_TMPDIR/snaps/`, beside ccm-ui's.
fn keep_snap(name: &str, png: &Path) {
    if std::env::var("CCM_WRITE_SNAPS").is_ok_and(|v| v == "1") {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("snaps");
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        let to = dir.join(format!("app-{name}.png"));
        std::fs::copy(png, &to).unwrap_or_else(|e| panic!("{} to {}: {e}", png.display(), to.display()));
    }
}

/// Runs every job on its own thread, each a separate process taking one of the target's slots.
pub fn render_all(jobs: &[Job]) -> Vec<Run> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = jobs.iter().map(|job| scope.spawn(move || render(job))).collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    })
}

/// How many binary processes run at once across the target: twice the cores, as `app-tests.sh` holds
/// the sampler to.
fn slots() -> usize {
    std::thread::available_parallelism().map_or(8, |n| n.get()) * 2
}

static RUNNING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// One of the target's slots, held while its process runs.
struct Slot;

impl Slot {
    fn take() -> Slot {
        let (count, freed) = &RUNNING;
        let mut running = count.lock().unwrap_or_else(PoisonError::into_inner);
        while *running >= slots() {
            running = freed.wait(running).unwrap_or_else(PoisonError::into_inner);
        }
        *running += 1;
        Slot
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let (count, freed) = &RUNNING;
        *count.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        freed.notify_one();
    }
}

/// A `--tree` dump's elements (layout rects, scrolling included), for the lookups ccm-ui's tests share.
pub fn parse_tree(raw: &str) -> Elements {
    let root: Value = serde_json::from_str(raw).unwrap_or_else(|e| panic!("tree: {e}"));
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let elements = root["elements"].as_array().map(Vec::as_slice).unwrap_or_default();
    Elements(
        elements
            .iter()
            .map(|e| Element {
                key: text(&e["key"]),
                path: text(&e["path"]).unwrap_or_default(),
                text: text(&e["text"]),
                label: text(&e["label"]),
                top: e["rect"][1].as_f64().unwrap_or_default(),
                width: e["rect"][2].as_f64().unwrap_or_default(),
                exiting: e["exiting"] == true,
            })
            .collect(),
    )
}
