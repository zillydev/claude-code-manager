//! `TestApp`: the whole app (`ccm_ui::app`) on a `RealBackend` over the store fixtures, under Rune's headless runtime.
//! Read-only tests share one laid-out copy of the fixtures; a test that changes them gets its own. The backend's clock
//! is pinned and its poller has no timer; every wait is for the backend's waker or Rune's own next wake, moved to on
//! Rune's virtual clock (no sleeps); and the backend shuts down when the `TestApp` drops. No CLI can start: Claude's program is `false` and agy is refused a home.

pub mod fixtures;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ccm_core::Backend;
use ccm_core::persist::{ConfigDir, RecordingOpener};
use ccm_core::real::{AGY_HOME_REFUSAL, LoginPath, RealBackend, RealConfig, agy_store};
use ccm_ui::State;
use rune::{Env, Runtime};

pub use fixtures::{Ids, long_session};

/// Bounds every wait: only a stuck backend or view reaches it.
pub const NEVER: Duration = Duration::from_secs(20);

/// What the backend's clock reads: 2026-12-07T00:00:00Z, after every fixture's newest line.
pub const NOW_MS: i64 = 1_796_601_600_000;

pub struct TestApp {
    pub rt: Runtime<State>,
    pub backend: Arc<RealBackend>,
    /// Where the fixtures lie: `claude/` (Claude's root) and `agy-home/`.
    pub root: PathBuf,
    /// Each fixture session's id by its fixture's name.
    pub ids: Ids,
    wakes: Receiver<()>,
    _config: tempfile::TempDir,
    _copy: Option<tempfile::TempDir>,
}

impl TestApp {
    /// The app on the shared read-only layout, its session list loaded.
    pub fn read_only() -> TestApp {
        let (root, ids, _lock) = shared();
        TestApp::on(root.to_path_buf(), ids.clone(), None)
    }

    /// The app on a fresh copy of the fixtures, which `prepare` may change before the app starts.
    pub fn mutating(prepare: impl FnOnce(&Path, &mut Ids)) -> TestApp {
        let copy = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
        let root = copy.path().canonicalize().unwrap_or_else(|e| panic!("canonicalize: {e}"));
        let mut ids = fixtures::lay_out(&root);
        prepare(&root, &mut ids);
        TestApp::on(root, ids, Some(copy))
    }

    fn on(root: PathBuf, ids: Ids, copy: Option<tempfile::TempDir>) -> TestApp {
        let config = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
        let backend = RealBackend::new(RealConfig {
            claude_root: root.join("claude"),
            claude_config_dir: Some(root.join("claude")),
            agy_root: agy_store(&root.join("agy-home")),
            agy_home: Err(AGY_HOME_REFUSAL.to_owned()),
            config_dir: ConfigDir::new(config.path()),
            cache_dir: None,
            claude_binary: Some(PathBuf::from("/usr/bin/false")),
            home: Some(root.clone()),
            login_path: Arc::new(LoginPath::fixed(None)),
            opener: Arc::new(RecordingOpener::new()),
            dev_build: false,
            local_offset: Arc::new(|_| 0),
            clock: Arc::new(|| NOW_MS),
            poll_interval: None,
            live: None,
        });
        let backend = Arc::new(backend.unwrap_or_else(|e| panic!("backend: {e}")));
        let (tx, wakes) = mpsc::channel();
        backend.add_waker(Arc::new(move || {
            tx.send(()).ok();
        }));
        let mut rt = ccm_ui::app(Arc::clone(&backend) as Arc<dyn Backend>).headless_runtime(ccm_ui::tokens::WINDOW, Env::new(true, 2.0));
        rt.set_paint_keep_strict(true);
        let mut app = TestApp { rt, backend, root, ids, wakes, _config: config, _copy: copy };
        app.pump_until("the session list", |rt| !rt.state.rows().is_empty());
        app
    }

    /// The id of fixture `name`'s session.
    pub fn id(&self, name: &str) -> &str {
        self.ids.get(name).unwrap_or_else(|| panic!("no fixture session {name:?} in {:?}", self.ids.keys()))
    }

    /// Frames until `done` holds. Between frames it takes a waiting backend event first; else, when the view waits on a
    /// timer of its own (a typing pause, a clock), it moves Rune's clock to that wake; else it waits for the backend.
    pub fn pump_until(&mut self, what: &str, done: impl Fn(&Runtime<State>) -> bool) {
        let deadline = Instant::now() + NEVER;
        loop {
            self.rt.frame(0.0);
            if done(&self.rt) {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                panic!("no {what} within {NEVER:?}");
            }
            if self.wakes.try_recv().is_ok() {
                continue;
            }
            if let Some(due) = self.rt.wake_deadline().filter(|due| *due > self.rt.clock) {
                self.rt.frame(due - self.rt.clock);
                continue;
            }
            if self.wakes.recv_timeout(left).is_err() {
                panic!("no {what} within {NEVER:?}");
            }
        }
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        self.backend.shutdown();
    }
}

/// The read-only layout every `read_only` app in this process shares, under `CARGO_TARGET_TMPDIR`. Its `.lock` stays
/// locked while this process lives, and `atexit` removes the layout as the test binary exits, passing or failing. A
/// layout whose lock is free belongs to a process that is gone (killed before its exit ran), so it is removed first;
/// one a live run holds, even paused in a debugger, is left alone.
fn shared() -> &'static (PathBuf, Ids, std::fs::File) {
    static SHARED: OnceLock<(PathBuf, Ids, std::fs::File)> = OnceLock::new();
    extern "C" fn remove_layout() {
        if let Some((root, ..)) = SHARED.get() {
            std::fs::remove_dir_all(root).ok();
        }
    }
    SHARED.get_or_init(|| {
        let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
        std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("{}: {e}", parent.display()));
        for old in std::fs::read_dir(parent).into_iter().flatten().filter_map(Result::ok) {
            let gone = std::fs::File::open(old.path().join(".lock")).is_ok_and(|lock| lock.try_lock().is_ok());
            if old.file_name().to_string_lossy().starts_with("ccm-fixtures-") && gone {
                std::fs::remove_dir_all(old.path()).ok();
            }
        }
        let dir = tempfile::Builder::new().prefix("ccm-fixtures-").tempdir_in(parent).unwrap_or_else(|e| panic!("tempdir: {e}"));
        let root = dir.keep().canonicalize().unwrap_or_else(|e| panic!("canonicalize: {e}"));
        let lock = std::fs::File::create(root.join(".lock")).unwrap_or_else(|e| panic!("{}: {e}", root.display()));
        lock.try_lock().unwrap_or_else(|e| panic!("{}: {e}", root.display()));
        let ids = fixtures::lay_out(&root);
        // SAFETY: registers a plain function with no arguments; it only reads a set OnceLock.
        unsafe { libc::atexit(remove_layout) };
        (root, ids, lock)
    })
}
