//! Headless runs of the real binary on the real backend over the store fixtures laid out in the run's own folder
//! (`Store`), its CLIs `ccm-replay` playing recorded traces. Rune's `--script --snap --tree` renders offscreen on the
//! virtual clock, so there is no window, and nothing reads or writes the user's data: each run gets its own HOME, Rune
//! dirs root, Claude config folder, agy home and app config folder under the test's temp folder. `live` streams
//! `--realtime` runs instead, on laid-out fixtures or, for the live walks, on a test's own sandbox (`live_sandbox`).

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use ccm_core::persist::{ConfigDir, MetaStore};
use ccm_core::store::{DiscoverCache, SessionFile};
/// What `live_sandbox` runs OpenCode with.
use ccm_core::testkit::opencode as opencode_kit;
use ccm_domain::backend::meta::MetaDoc;
use ccm_domain::backend::transcript::Transcript;
use serde_json::Value;

#[allow(dead_code)]
pub mod agy;
#[allow(dead_code)]
#[path = "../../../ccm-ui/tests/support/fixtures.rs"]
pub mod fixtures;
#[path = "../../../ccm-ui/tests/shared/gpu_slot.rs"]
pub mod gpu_slot;
#[allow(dead_code)]
#[path = "../../../ccm-ui/tests/support/replay.rs"]
pub mod replay;
#[path = "../../../ccm-ui/tests/shared/elements.rs"]
mod shared;
// The offline target's dry run spawns the live walks on the fixtures and leaves the sandbox's checks to the live one.
#[allow(dead_code)]
pub mod live;
#[allow(dead_code)]
#[path = "../../../ccm-core/tests/shared/live_sandbox.rs"]
pub mod live_sandbox;
use shared::Element;
pub use shared::Elements;

const BIN: &str = env!("CARGO_BIN_EXE_ccm-app");
/// How long a replay may take to reach a hold.
pub const NEVER: Duration = Duration::from_secs(20);

pub use fixtures::Ids;
pub use replay::{For, Replay};

/// A window (`WxH`) every laid-out session's row fits in.
pub const TALL: &str = "1280x2000";

/// What a run's store holds.
#[derive(Clone, Copy)]
pub enum Store {
    /// Every store fixture (`fixtures::lay_out`).
    Fixtures,
    /// The fixtures and the generated 2,000-turn session, `long`.
    Long,
}

/// The fixtures a run reads, its session meta (`session-meta.json`, from the laid-out folder and ids) and the traces
/// its CLIs play.
#[derive(Clone, Copy)]
pub struct Seed<'a> {
    pub store: Store,
    pub meta: Option<Meta>,
    pub plays: Plays<'a>,
}

/// A run's session meta, from its laid-out folder and ids.
pub type Meta = fn(&Path, &Ids) -> MetaDoc;
/// The trace each CLI plays, built in the run's folder (where a trace or the lines it appends can be written).
pub type Plays<'a> = &'a [(Who<'a>, fn(&Path) -> Replay)];

/// Whose CLI a trace plays.
#[derive(Clone, Copy)]
pub enum Who<'a> {
    /// A laid-out fixture's session, by fixture name.
    Fixture(&'a str),
    /// Any Claude session no other trace names: a session the run starts.
    NewClaude,
    /// Every Agy session, a new one included: agy is started without its session id.
    NewAgy,
    /// Every Codex session, a new one included: `codex app-server` is started without its thread's id.
    Codex,
}

impl Seed<'static> {
    pub const FIXTURES: Seed<'static> = Seed { store: Store::Fixtures, meta: None, plays: &[] };
    pub const LONG: Seed<'static> = Seed { store: Store::Long, meta: None, plays: &[] };
}

impl<'a> Seed<'a> {
    pub const fn meta(self, meta: Meta) -> Seed<'a> {
        Seed { meta: Some(meta), ..self }
    }

    pub const fn plays(self, plays: Plays<'a>) -> Seed<'a> {
        Seed { plays, ..self }
    }
}

/// The uuids of session `id`'s assistant lines that say something in text, oldest first, as laid out under `root`.
pub fn replies(root: &Path, id: &str) -> Vec<String> {
    let projects = root.join("claude/projects");
    let dirs = std::fs::read_dir(&projects).unwrap_or_else(|e| panic!("{}: {e}", projects.display()));
    let file = dirs.filter_map(Result::ok).map(|d| d.path().join(format!("{id}.jsonl"))).find(|p| p.is_file());
    let file = file.unwrap_or_else(|| panic!("no file for {id}"));
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let says = |v: &Value| v["message"]["content"].as_array().is_some_and(|c| c.iter().any(|b| b["type"] == "text"));
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["type"] == "assistant" && says(v))
        .filter_map(|v| v["uuid"].as_str().map(str::to_owned))
        .collect()
}

/// Lays `seed` out in `dir` and points `command` at it: Claude's config dir, agy's home, an empty Codex home, the app's config dir and a
/// `PATH` whose `claude` and `agy` are `ccm-replay` (a session no trace names starts nothing). Returns the ids.
pub fn lay(seed: &Seed, dir: &Path, command: &mut Command) -> Ids {
    let ids = lay_store(seed.store, dir);
    let config = ConfigDir::new(dir.join("config"));
    std::fs::create_dir_all(config.path()).unwrap_or_else(|e| panic!("{}: {e}", config.path().display()));
    if let Some(meta) = seed.meta {
        MetaStore::new(config.meta_json()).save(&MetaDoc::default(), meta(dir, &ids)).unwrap_or_else(|e| panic!("session-meta.json: {e}"));
    }
    let id = |name: &str| ids.get(name).cloned().unwrap_or_else(|| panic!("no fixture {name:?}"));
    let who = |who: &Who| match who {
        Who::Fixture(name) => For::Session(id(name)),
        Who::NewClaude => For::AnyClaude,
        Who::NewAgy => For::Agy,
        Who::Codex => For::Codex,
    };
    let plays: BTreeMap<For, Replay> = seed.plays.iter().map(|(name, play)| (who(name), play(dir))).collect();
    let cli = dir.join("cli");
    replay::install(&cli, &plays);
    let path = std::env::var("PATH").unwrap_or_default();
    let (agy_home, codex, opencode) = (dir.join("agy-home"), dir.join("codex"), dir.join("opencode"));
    for folder in [&agy_home, &codex, &opencode] {
        std::fs::create_dir_all(folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
    }
    command
        .env("PATH", format!("{}:{path}", cli.display()))
        .env("CLAUDE_CONFIG_DIR", dir.join("claude"))
        .env("CCM_AGY_HOME", &agy_home)
        .env("CODEX_HOME", &codex)
        .env("CCM_OPENCODE_HOME", &opencode)
        .env("CLAUDE_CODE_MANAGER_CONFIG_DIR", config.path());
    ids
}

/// Lays `store` out under `dir`: its sessions' ids by fixture name.
fn lay_store(store: Store, dir: &Path) -> Ids {
    let mut ids = fixtures::lay_out(dir);
    if let Store::Long = store {
        ids.insert("long".into(), fixtures::long_session(dir, 2_000));
    }
    ids
}

/// `store` laid out in a folder `name` of its own and read back as the app's store reads it: each of `fixtures`' id
/// and transcript, for a script's keys.
pub fn read_back<const N: usize>(name: &str, store: Store, fixtures: [&str; N]) -> [(String, Transcript); N] {
    let dir = claim(name);
    let ids = lay_store(store, &dir);
    let roots = ccm_core::store::Roots { claude: Some(dir.join("claude")), ..Default::default() };
    let store = ccm_core::store::Store::new(roots, DiscoverCache::in_memory());
    let rows = store.discover().unwrap_or_else(|e| panic!("{name}: discovering the fixtures: {e}")).rows;
    fixtures.map(|fixture| {
        let id = ids.get(fixture).cloned().unwrap_or_else(|| panic!("{name}: no fixture {fixture:?}"));
        let row = rows.iter().find(|r| r.id.as_str() == id).unwrap_or_else(|| panic!("{name}: discovery lists no {fixture}"));
        let opened = store
            .open(&SessionFile::from(row), None, ccm_core::store::Generating::Draw)
            .unwrap_or_else(|e| panic!("{name}: opening {fixture}: {e}"));
        (id, opened.transcript)
    })
}

/// Set only by `client/scripts/app-tests.sh`, once its structure gates and the tooling test passed.
pub const APP_TESTS_ENV: &str = "CCM_APP_TESTS";
/// Set by `client/scripts/app-tests.sh` too, and handed to every run (`bare`): ccm-app then refuses to start unless Rune
/// sees the run as headless, whatever its flags.
pub const REQUIRE_HEADLESS_ENV: &str = "CCM_REQUIRE_HEADLESS";

pub struct Run {
    pub png: Vec<u8>,
    pub tree: Elements,
    pub stderr: String,
    /// The laid-out sessions' ids by fixture name.
    pub ids: Ids,
    /// Every line each replay was sent, by the play it ran for (`agy`, `any-claude`, a session id).
    pub wire: BTreeMap<String, Vec<Value>>,
}

/// One headless run on `seed`, a script from `tests/scripts/` read at the end or at its mark `at`, a PNG
/// unless `tree_only`, and the window's `--size` when not the opening one. `name` names the run's folder and must be
/// unique in the target.
pub struct Job<'a> {
    pub name: &'a str,
    pub seed: Seed<'a>,
    pub script: &'a str,
    pub window: Option<&'a str>,
    pub relaunch: Option<&'a str>,
    pub tree_only: bool,
    pub size: Option<&'a str>,
    pub at: Option<&'a str>,
}

impl<'a> Job<'a> {
    /// `script` on `seed`, its tree only.
    pub fn walk(name: &'a str, seed: Seed<'a>, script: &'a str) -> Job<'a> {
        Job { window: None, relaunch: None, name, seed, script, tree_only: true, size: None, at: None }
    }

    /// `walk` in a window every laid-out session's row fits in, so the script's tap on one finds it drawn.
    pub fn walk_tall(name: &'a str, seed: Seed<'a>, script: &'a str) -> Job<'a> {
        Job { size: Some(TALL), ..Job::walk(name, seed, script) }
    }

    /// `walk`, read at the script's mark `mark`.
    pub fn walk_at(name: &'a str, seed: Seed<'a>, script: &'a str, mark: &'a str) -> Job<'a> {
        Job { at: Some(mark), ..Job::walk(name, seed, script) }
    }

    /// `script` on `seed` at `size`, as a PNG and its tree.
    pub fn shot(name: &'a str, seed: Seed<'a>, script: &'a str, size: Option<&'a str>) -> Job<'a> {
        Job { window: None, relaunch: None, name, seed, script, tree_only: false, size, at: None }
    }

    /// The first frame of `seed` at `size` (`WxH` in points, or the opening size) drawn once the store's first listing
    /// is in, as a PNG and its tree: discovery runs on the backend's worker, so frame 0 alone can draw an empty list.
    pub fn snap(name: &'a str, seed: Seed<'a>, size: Option<&'a str>) -> Job<'a> {
        Job { window: None, relaunch: None, name, seed, script: LISTED, tree_only: false, size, at: Some("listed") }
    }
}

/// A script that only waits, at its mark `listed`, for the fixtures' first listing: the top row, `shapes/long-line`'s,
/// since a keyed mark must be on screen.
const LISTED: &str = "listed.json";

/// The least `wait_s` a script's first `session:` event may give the store's first listing, which a loaded Mac can take
/// seconds to discover.
pub const LISTING_WAIT_S: f64 = 20.0;

pub fn script(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scripts").join(name)
}

/// The one way a test runs the binary: `set` adds its arguments and environment, and the run holds
/// one of this Mac's GPU slots (`gpu_slot`). It is refused before anything spawns unless `app-tests.sh` vouched for the build.
pub fn spawn(dir: &Path, set: impl FnOnce(&mut Command)) -> Output {
    assert!(
        std::env::var(APP_TESTS_ENV).is_ok_and(|v| v == "1"),
        "run client/scripts/app-tests.sh: binary tests run only after its structure gates and tooling test"
    );
    let (home, codex, opencode) = (dir.join("home"), dir.join("codex"), dir.join("opencode"));
    for folder in [&home, &codex, &opencode] {
        std::fs::create_dir_all(folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
    }
    let mut command = bare();
    command
        // Rune's debug self-check then panics, naming the subtree, on paint a release build would have copied stale.
        .env("RUNE_PAINT_KEEP_STRICT", "1")
        .env("RUNE_PERF_WARN", "0")
        // Anything that still reached for an app folder or ~/.claude would land here, not in the user's.
        .env("HOME", &home)
        .env("RUNE_DIRS_ROOT", dir.join("dirs"))
        .env("CLAUDE_CONFIG_DIR", dir.join("claude"))
        // Codex's and OpenCode's stores, read only: empty ones of the run's own, never the user's.
        .env("CODEX_HOME", &codex)
        .env("CCM_OPENCODE_HOME", &opencode);
    set(&mut command);
    // After the test's own settings, so an env_clear() there cannot strip it.
    mark(&mut command);
    let _slot = gpu_slot::take();
    command.output().unwrap_or_else(|e| panic!("{BIN}: {e}"))
}

/// What a run may take from the test's own environment: the tools' `PATH`, the temp dir and the locale. Everything else
/// a run reads (HOME, every config dir, agy's home and store) the test names itself, so an override in the shell that ran
/// the tests (`CLAUDE_CODE_MANAGER_CONFIG_DIR`, `CCM_AGY_ROOT`, `XDG_CONFIG_HOME`) never leads a run out of its folder.
pub const PASSED: [&str; 7] = ["PATH", "TMPDIR", "LANG", "LC_ALL", "USER", "LOGNAME", "RUST_BACKTRACE"];

/// The binary with an empty environment but `PASSED` and app-tests.sh's `REQUIRE_HEADLESS_ENV` (`mark`).
pub fn bare() -> Command {
    let mut command = bare_of(Path::new(BIN));
    mark(&mut command);
    command
}

/// Hands `command` app-tests.sh's `REQUIRE_HEADLESS_ENV`; each launch applies it again last, after everything else it set.
pub fn mark(command: &mut Command) {
    assert!(
        std::env::var(REQUIRE_HEADLESS_ENV).is_ok_and(|v| v == "1"),
        "run client/scripts/app-tests.sh: it marks every binary run {REQUIRE_HEADLESS_ENV}=1, so none opens a window"
    );
    command.env(REQUIRE_HEADLESS_ENV, "1");
}

/// `program` with an empty environment but `PASSED`.
pub fn bare_of(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env_clear();
    for key in PASSED {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command
}

/// Every run name the target has claimed, so a copy-pasted Job name fails loudly instead of two runs sharing a label.
static CLAIMED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// A run's own fresh folder, `headless-<name>-XXXXXX` under the target's temp dir: another test process, or another
/// checkout sharing the target dir, never reaches it. Removed when dropped, and kept (its path printed) when the test fails.
pub struct Claimed(tempfile::TempDir);

impl Deref for Claimed {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.0.path()
    }
}

impl AsRef<Path> for Claimed {
    fn as_ref(&self) -> &Path {
        self.0.path()
    }
}

impl Drop for Claimed {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.disable_cleanup(true);
            eprintln!("kept the failed run's folder {}", self.0.path().display());
        }
    }
}

pub fn claim(name: &str) -> Claimed {
    let fresh = CLAIMED.lock().unwrap_or_else(PoisonError::into_inner).insert(name.to_owned());
    assert!(fresh, "{name}: another run in this test target has the same name; give each Job its own name");
    let dir = tempfile::Builder::new()
        .prefix(&format!("headless-{name}-"))
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    Claimed(dir)
}

pub fn render(job: &Job) -> Run {
    let dir = claim(job.name);
    let (png, tree) = (dir.join("snap.png"), dir.join("tree.json"));
    let mut ids = Ids::new();
    let out = spawn(&dir, |command| {
        ids = lay(&job.seed, &dir, command);
        command.arg("--script").arg(script(job.script));
        if !job.tree_only {
            command.arg("--snap").arg(&png);
        }
        if let Some(size) = job.size {
            command.arg("--size").arg(size);
        }
        if let Some(mark) = job.at {
            command.arg("--at").arg(format!("mark:{mark}"));
        }
        if let Some(window) = job.window {
            command.arg("--window").arg(window);
        }
        if let Some(windows) = job.relaunch {
            command.arg("--relaunch-windows").arg(windows);
        }
        command.arg("--tree").arg(&tree);
    });
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{} run failed ({}): {stderr}", job.name, out.status);
    let read = |path: &Path| std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    if !job.tree_only {
        keep_snap(job.name, &png);
    }
    let (png, tree) = (if job.tree_only { Vec::new() } else { read(&png) }, parse_tree(&String::from_utf8_lossy(&read(&tree))));
    Run { png, tree, stderr, ids, wire: wire(&dir.join("cli")) }
}

/// The lines each replay under `cli` was sent, by play.
fn wire(cli: &Path) -> BTreeMap<String, Vec<Value>> {
    let logs = std::fs::read_dir(cli).unwrap_or_else(|e| panic!("{}: {e}", cli.display())).filter_map(Result::ok).map(|e| e.path());
    let logs = logs.filter_map(|path| Some((path.file_name()?.to_str()?.strip_prefix("stdin-")?.strip_suffix(".log")?.to_owned(), path)));
    logs.map(|(who, path)| {
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        (who, text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
    })
    .collect()
}

/// Under `CCM_WRITE_SNAPS=1`, a copy of run `name`'s picture in `$CARGO_TARGET_TMPDIR/snaps/`, beside ccm-ui's.
pub fn keep_snap(name: &str, png: &Path) {
    if std::env::var("CCM_WRITE_SNAPS").is_ok_and(|v| v == "1") {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("snaps");
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        let to = dir.join(format!("app-{name}.png"));
        std::fs::copy(png, &to).unwrap_or_else(|e| panic!("{} to {}: {e}", png.display(), to.display()));
    }
}

/// Runs every job on its own thread, each a separate process holding a GPU slot.
pub fn render_all(jobs: &[Job]) -> Vec<Run> {
    std::thread::scope(|scope| {
        let handles: Vec<_> = jobs.iter().map(|job| scope.spawn(move || render(job))).collect();
        handles.into_iter().map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    })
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
                baseline: e["baseline"].as_f64(),
                exiting: e["exiting"] == true,
            })
            .collect(),
    )
}
