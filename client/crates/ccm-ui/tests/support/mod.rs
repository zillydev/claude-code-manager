//! `TestApp`: the whole app (`ccm_ui::app`) on a `RealBackend` over the store fixtures, under Rune's headless runtime.
//! Read-only tests share one laid-out copy of the fixtures; a test that changes them gets its own, and an empty store is
//! a folder of its own. The Manager's own files (settings, tags and notes, drafts, returned and pending prompts) start
//! as a `Seed` writes them through the backend's stores, in a config folder each app has to itself. The backend's
//! clock reads a value the test moves and its poller has no timer; every wait is for the backend's waker or Rune's own
//! next wake, moved to on Rune's virtual clock (no sleeps); and the backend shuts down when the `TestApp` drops. A CLI
//! starts only where the `Seed` named a recorded trace for it (`replay`); agy is otherwise refused a home.

pub mod commands;
pub mod fixtures;
pub mod fleet;
pub mod opencode;
pub mod replay;
pub mod reply_timestamps;
pub mod screenshots;
#[path = "../../../ccm-core/tests/shared/append.rs"]
mod shared_append;
pub mod tool_tokens;
pub mod turn_context;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use ccm_core::Command;
use ccm_core::persist::{ConfigDir, ConfigStore, MetaStore, RecordingOpener};
use ccm_core::real::{AGY_HOME_REFUSAL, LoginEnv, RealBackend, RealConfig, agy_store, wall_clock};
use ccm_core::store::{DiscoverCache, Generating, OpenCache, Roots, SessionFile, Store as SessionStore};
use ccm_core::testkit::opencode::{FakeService, Hold};
use ccm_domain::backend::chat::{ChatCommand, PromptId, SendMode};
use ccm_domain::backend::meta::MetaDoc;
use ccm_domain::backend::settings::Config;
use ccm_domain::{SessionId, SessionRow};
use ccm_ui::WindowShell;
use rune::{App, Env, Runtime};

pub use fixtures::{Ids, NOW_MS, lay_out_codex, long_session, messages, session_file};
pub use opencode::lay_out_opencode;
pub use replay::{For, Replay};
pub use shared_append::append;

/// Bounds every wait: only a stuck backend or view reaches it.
pub const NEVER: Duration = Duration::from_secs(20);
/// How long the backend must stay quiet before `pump_until` moves the clocks on to a timer.
const QUIET: Duration = Duration::from_millis(25);
/// A short frame in whole milliseconds so the backend clock keeps pace with Rune.
const WAKE_STEP: Duration = Duration::from_millis(16);

/// How many of each replay's last stdin lines, and how much of each, a timed-out wait on a host reports.
const REPORT_LINES: usize = 40;
const REPORT_WIDTH: usize = 240;

/// At most this many frames settle a started app's first view.
const SETTLE_FRAMES: usize = 8;

/// Device pixels a point in every runtime here.
pub const SCALE: f32 = 2.0;

pub struct TestApp {
    pub rt: Runtime<WindowShell>,
    pub backend: Arc<RealBackend>,
    /// The remote machines a `Seed` added, behind the backend the app runs on.
    pub fleet: Option<Arc<fleet::Fleet>>,
    /// Where the fixtures lie: `claude/` (Claude's root) and `agy-home/`.
    pub root: PathBuf,
    /// Each fixture session's id by its fixture's name.
    pub ids: Ids,
    /// The Manager's own folder.
    pub config: ConfigDir,
    /// What Open in Zed was asked to open.
    pub opener: Arc<RecordingOpener>,
    clock: Arc<AtomicI64>,
    /// When the backend's clock began to run with the wall's, for a `serving` one.
    runs: Option<Instant>,
    /// What the service keeps back until the test ends (`keep`).
    kept: Vec<Hold>,
    /// OpenCode's service, where a recording plays it.
    pub service: Option<FakeService>,
    holds: BTreeMap<String, PathBuf>,
    /// The writers keeping replays at their holds, by hold.
    holding: BTreeMap<String, replay::Release>,
    wakes: Receiver<()>,
    _config: tempfile::TempDir,
    _copy: Option<tempfile::TempDir>,
}

/// Readies a copy of the store before the backend reads it.
type Prepare = Box<dyn FnOnce(&Path, &mut Ids)>;
type EditSettings = Box<dyn FnOnce(&mut Config)>;
type EditMeta = Box<dyn FnOnce(&mut MetaDoc, &Ids)>;
type WriteFiles = Box<dyn FnOnce(&ConfigDir, &Ids)>;

/// Where a `TestApp`'s sessions come from.
enum Store {
    Shared { long: bool },
    Copy { prepare: Prepare, long: bool },
    Empty,
}

#[derive(Default)]
struct SeedRelaunch {
    session: Option<String>,
    sidebar: Option<ccm_ui::RelaunchSidebar>,
    filters: Option<ccm_ui::RelaunchFilters>,
    hosted: Vec<String>,
}

/// What a `TestApp` starts on: the window, the store, the Manager's own files and the CLIs.
pub struct Seed {
    size: (f32, f32),
    dark: bool,
    store: Store,
    settings: Vec<EditSettings>,
    meta: Vec<EditMeta>,
    files: Vec<WriteFiles>,
    plays: Vec<(Play, Replay)>,
    /// The login shell's variables the CLIs get (`LoginEnv`).
    login: Vec<(String, String)>,
    clock: i64,
    serves: Option<String>,
    mounted: bool,
    draw: Option<ccm_ui::state::capture::Draw>,
    remotes: Vec<fleet::Remote>,
    fleet: bool,
    late: Option<fleet::Kind>,
    update: Option<Arc<dyn ccm_ui::UpdateHost>>,
    /// Windows to reopen on startup, as `--relaunch-windows` asks after an update restart.
    envelopes: Vec<ccm_ui::RelaunchWindow>,
    relaunch: Vec<SeedRelaunch>,
}

/// Which session a seeded `Replay` plays for, before the ids are known.
enum Play {
    Fixture(String),
    AnyClaude,
    Hostless,
    Agy,
    AgyUsage,
    Codex,
}

impl Seed {
    pub fn envelopes(mut self, windows: Vec<ccm_ui::RelaunchWindow>) -> Self {
        if let Some(first) = windows.first() {
            let (w, h) = first.kind.capabilities().default_size;
            self.size = (w as f32, h as f32);
        }
        self.envelopes = windows;
        self
    }

    /// The window at its opening size, dark, on the shared fixtures, nothing else seeded.
    pub fn new() -> Seed {
        Seed {
            size: ccm_ui::tokens::WINDOW,
            dark: true,
            store: Store::Shared { long: false },
            settings: Vec::new(),
            meta: Vec::new(),
            files: Vec::new(),
            plays: Vec::new(),
            login: Vec::new(),
            clock: NOW_MS,
            serves: None,
            mounted: true,
            draw: None,
            remotes: Vec::new(),
            fleet: false,
            late: None,
            update: None,
            envelopes: Vec::new(),
            relaunch: Vec::new(),
        }
    }

    pub fn size(mut self, size: (f32, f32)) -> Seed {
        self.size = size;
        self
    }

    /// The system appearance light, and the theme with it.
    pub fn light(mut self) -> Seed {
        self.dark = false;
        self.settings(|c| c.theme = "light".into())
    }

    /// A store with no sessions at all.
    pub fn empty(mut self) -> Seed {
        self.store = Store::Empty;
        self
    }

    /// Include the generated 2,000-turn session on the shared layout or the requested copy.
    pub fn with_long(mut self) -> Seed {
        self.store = match self.store {
            Store::Shared { .. } => Store::Shared { long: true },
            Store::Copy { prepare, .. } => Store::Copy { prepare, long: true },
            Store::Empty => Store::Copy { prepare: Box::new(as_laid_out), long: true },
        };
        self
    }

    /// A fresh copy of the store, as `copy` with nothing added: for a case that writes to it.
    pub fn copied(self) -> Seed {
        self.copy(as_laid_out)
    }

    /// The shared fixtures and the Codex sessions beside them (`fixtures::CODEX_SESSIONS`), on a copy of its own.
    pub fn with_codex(self) -> Seed {
        self.copy(lay_out_codex)
    }

    /// The shared fixtures and OpenCode's sessions beside them (`opencode::lay_out_opencode`), on a copy of its own.
    pub fn with_opencode(self) -> Seed {
        self.copy(lay_out_opencode)
    }

    /// OpenCode's service runs and plays `recording`, whose times are those of the playing: the backend's clock is the
    /// wall's, as the driver has checks of its own to make on time.
    pub fn serving(mut self, recording: &str) -> Seed {
        self.serves = Some(recording.to_owned());
        self.copied()
    }

    pub fn copy(mut self, prepare: impl FnOnce(&Path, &mut Ids) + 'static) -> Seed {
        self.store = Store::Copy { prepare: Box::new(prepare), long: false };
        self
    }

    /// `copy` with `more` done to the store it readied.
    pub fn and_copy(mut self, more: impl FnOnce(&Path, &mut Ids) + 'static) -> Seed {
        self.store = match self.store {
            Store::Copy { prepare, long } => {
                let both = move |root: &Path, ids: &mut Ids| {
                    prepare(root, ids);
                    more(root, ids);
                };
                Store::Copy { prepare: Box::new(both), long }
            }
            Store::Shared { long } => Store::Copy { prepare: Box::new(more), long },
            Store::Empty => panic!("an empty store has nothing to add to"),
        };
        self
    }

    /// `config.json` as `edit` leaves the defaults.
    pub fn settings(mut self, edit: impl FnOnce(&mut Config) + 'static) -> Seed {
        self.settings.push(Box::new(edit));
        self
    }

    /// `session-meta.json` (tags, aliases, notes, bookmarks) as `edit` writes it, given the fixtures' ids.
    pub fn meta(mut self, edit: impl FnOnce(&mut MetaDoc, &Ids) + 'static) -> Seed {
        self.meta.push(Box::new(edit));
        self
    }

    /// Any other of the Manager's files, written through its store (`ComposerStore`, `ReturnedStore`, `PendingStore`).
    pub fn files(mut self, write: impl FnOnce(&ConfigDir, &Ids) + 'static) -> Seed {
        self.files.push(Box::new(write));
        self
    }

    /// `play` for fixture `name`'s session when a host starts it.
    pub fn replay(mut self, name: &str, play: Replay) -> Seed {
        self.plays.push((Play::Fixture(name.to_owned()), play));
        self
    }

    /// `play` for any Claude session no other trace names: a new session's first host among them.
    pub fn replay_any(mut self, play: Replay) -> Seed {
        self.plays.push((Play::AnyClaude, play));
        self
    }

    /// `play` for every Claude run with no session: a probe, or a title asked of no host.
    pub fn replay_hostless(mut self, play: Replay) -> Seed {
        self.plays.push((Play::Hostless, play));
        self
    }

    /// `key` set to `value` in the login shell's environment, which the CLIs get beside the app's own.
    pub fn login_var(mut self, key: &str, value: &str) -> Seed {
        self.login.push((key.to_owned(), value.to_owned()));
        self
    }

    /// `play` for every agy host, which also gives agy a home of its own to run in.
    pub fn replay_agy(mut self, play: Replay) -> Seed {
        self.plays.push((Play::Agy, play));
        self
    }

    /// `play` for `agy usage --json`, ahead of `replay_agy` (which still answers `agy acp`).
    pub fn replay_agy_usage(mut self, play: Replay) -> Seed {
        self.plays.push((Play::AgyUsage, play));
        self
    }

    /// `play` for every `codex app-server` a host starts (Codex is started without its thread's id).
    pub fn replay_codex(mut self, play: Replay) -> Seed {
        self.plays.push((Play::Codex, play));
        self
    }

    /// The backend's clock at `ms` when the app starts.
    pub fn clock(mut self, ms: i64) -> Seed {
        self.clock = ms;
        self
    }

    /// No frame run yet: the view has not mounted, so the window is open to the router but not listening for links.
    pub fn unmounted(mut self) -> Seed {
        self.mounted = false;
        self
    }

    /// Copy as image drawn by `draw` in place of the offscreen renderer.
    pub fn drawing(mut self, draw: ccm_ui::state::capture::Draw) -> Seed {
        self.draw = Some(draw);
        self
    }

    /// Remote machines beside This Mac, each configured in Settings and served from a store of its own (`fleet`).
    /// The installed-update watcher the app asks, in place of none.
    pub fn update(mut self, host: Arc<dyn ccm_ui::UpdateHost>) -> Seed {
        self.update = Some(host);
        self
    }

    /// The first window opens fixture `name`'s session, as `--relaunch-session` asks after an update's restart.
    pub fn relaunch(mut self, name: &str) -> Seed {
        self.relaunch = vec![SeedRelaunch { session: Some(name.to_owned()), ..SeedRelaunch::default() }];
        self
    }

    /// Reopens each `(fixture, sidebar)` window, as `--relaunch-windows` asks after a multi-window update restart.
    pub fn relaunch_windows(mut self, windows: Vec<(Option<&str>, Option<ccm_ui::RelaunchSidebar>)>) -> Seed {
        self.relaunch = windows
            .into_iter()
            .map(|(name, sidebar)| SeedRelaunch { session: name.map(str::to_owned), sidebar, ..SeedRelaunch::default() })
            .collect();
        self
    }

    /// Reopens each `(fixture, filters)` window, as `--relaunch-windows` asks with preserved project/provider filters.
    pub fn relaunch_filtered(mut self, windows: Vec<(Option<&str>, Option<ccm_ui::RelaunchFilters>)>) -> Seed {
        self.relaunch = windows
            .into_iter()
            .map(|(name, filters)| SeedRelaunch { session: name.map(str::to_owned), filters, ..SeedRelaunch::default() })
            .collect();
        self
    }

    /// Reopens one window showing `session` and claiming `hosted` sessions back onto it after an update restart.
    pub fn relaunch_hosted(mut self, session: Option<&str>, hosted: &[&str]) -> Seed {
        self.relaunch = vec![SeedRelaunch {
            session: session.map(str::to_owned),
            hosted: hosted.iter().map(|s| (*s).to_owned()).collect(),
            ..SeedRelaunch::default()
        }];
        self
    }

    pub fn remotes(mut self, remotes: Vec<fleet::Remote>) -> Seed {
        let configs: Vec<_> = remotes.iter().map(fleet::Remote::config).collect();
        self.settings.push(Box::new(move |c| c.device.machines = configs));
        self.remotes = remotes;
        self
    }

    /// Runs on a `Fleet` even with no remotes, so a case can have This Mac's daemon say more than its replays do.
    pub fn on_fleet(mut self) -> Seed {
        self.fleet = true;
        self
    }

    /// No session list arrives until `Fleet::release`, and the app starts without waiting for one.
    pub fn late_list(self) -> Seed {
        self.late(|e| matches!(e, ccm_domain::Event::Sessions(_)))
    }

    /// As `late_list`, for the names, tags and kept workers.
    pub fn late_meta(self) -> Seed {
        self.late(|e| matches!(e, ccm_domain::Event::Meta { .. }))
    }

    fn late(mut self, kind: fleet::Kind) -> Seed {
        self.late = Some(kind);
        self.fleet = true;
        self.mounted = false;
        self
    }

    pub fn start(self) -> TestApp {
        let Seed {
            size,
            dark,
            store,
            settings,
            meta,
            files,
            plays,
            login,
            clock,
            serves,
            mounted,
            draw,
            remotes,
            fleet,
            late,
            update,
            envelopes,
            relaunch,
        } = self;
        let appends = plays.iter().any(|(_, play)| play.appends());
        assert!(
            !(appends && matches!(store, Store::Shared { .. })),
            "a replay with --append writes to its session's file, which every test shares here: start it on Seed::copied()"
        );
        let (root, ids, caches, copy) = match store {
            Store::Shared { long } => {
                let layout = if long { &SHARED_LONG } else { &SHARED };
                let s = layout.get_or_init(|| init_shared(long));
                (s.root.clone(), s.ids.clone(), Some(s.caches.clone()), None)
            }
            Store::Copy { prepare, long } => {
                let (copy, root) = temp_root();
                let mut ids = fixtures::lay_out(&root);
                prepare(&root, &mut ids);
                let caches = long.then(|| warm(&root, &mut ids, true));
                (root, ids, caches, Some(copy))
            }
            Store::Empty => {
                let (copy, root) = temp_root();
                std::fs::create_dir_all(root.join("claude/projects")).unwrap_or_else(|e| panic!("{e}"));
                (root, Ids::new(), None, Some(copy))
            }
        };
        let config_dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
        let config = ConfigDir::new(config_dir.path().canonicalize().unwrap_or_else(|e| panic!("canonicalize: {e}")));
        let by_id: BTreeMap<For, Replay> = plays
            .into_iter()
            .map(|(play, replay)| {
                let who = match play {
                    Play::Fixture(name) => For::Session(id_of(&ids, &name).to_owned()),
                    Play::AnyClaude => For::AnyClaude,
                    Play::Hostless => For::Hostless,
                    Play::Agy => For::Agy,
                    Play::AgyUsage => For::AgyUsage,
                    Play::Codex => For::Codex,
                };
                (who, replay)
            })
            .collect();
        let agy_runs = by_id.contains_key(&For::Agy) || by_id.contains_key(&For::AgyUsage);
        let cli = config.path().join("cli");
        let holds = replay::install(&cli, &by_id);
        let mut config_doc = Config::default();
        config_doc.sessions.agy.binary_path = cli.join("agy").display().to_string();
        config_doc.sessions.codex.binary_path = cli.join("codex").display().to_string();
        config_doc.sessions.opencode.binary_path = cli.join("opencode").display().to_string();
        let service = serves.map(|recording| {
            let (service, starts) = opencode::serve(&root, &recording);
            replay::opencode(&cli, &starts);
            service
        });
        if service.is_none() && copy.is_some() {
            opencode::switch_off(&root);
        }
        settings.into_iter().for_each(|edit| edit(&mut config_doc));
        ConfigStore::new(config.config_json()).save(config_doc).unwrap_or_else(|e| panic!("config.json: {e}"));
        if !meta.is_empty() {
            let mut doc = MetaDoc::default();
            meta.into_iter().for_each(|edit| edit(&mut doc, &ids));
            MetaStore::new(config.meta_json()).save(&MetaDoc::default(), doc).unwrap_or_else(|e| panic!("session-meta.json: {e}"));
        }
        files.into_iter().for_each(|write| write(&config, &ids));
        let runs = service.is_some().then(Instant::now);
        let clock = Arc::new(AtomicI64::new(if runs.is_some() { wall_clock()() } else { clock }));
        let agy_home = if agy_runs { Ok(config.path().join("agy-home")) } else { Err(AGY_HOME_REFUSAL.to_owned()) };
        let (cache_dir, open_cache) = caches
            .map(|caches| {
                let src = caches.cache_db;
                let dir = config.path().join("cache");
                std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
                let dst = dir.join("discover-cache.db");
                std::fs::copy(&src, &dst).unwrap_or_else(|e| panic!("{} -> {}: {e}", src.display(), dst.display()));
                (dir, caches.open_cache)
            })
            .unzip();
        let opener = Arc::new(RecordingOpener::new());
        let backend = RealBackend::new(RealConfig {
            claude_root: root.join("claude"),
            claude_config_dir: Some(root.join("claude")),
            agy_root: agy_store(&root.join("agy-home")),
            codex_root: root.join("codex"),
            opencode: Some(opencode::home_in(&root)),
            agy_home,
            config_dir: config.clone(),
            cache_dir,
            open_cache,
            claude_binary: Some(cli.join("claude")),
            home: Some(root.clone()),
            login_env: Arc::new(LoginEnv::fixed(login)),
            opener: opener.clone(),
            dev_build: false,
            local_offset: Arc::new(|_| 0),
            clock: {
                let clock = Arc::clone(&clock);
                Arc::new(move || at(&clock, runs))
            },
            poll_interval: None,
            shims: None,
            live: None,
        });
        let backend = Arc::new(backend.unwrap_or_else(|e| panic!("backend: {e}")));
        let fleet = (fleet || !remotes.is_empty()).then(|| {
            let clock = Arc::clone(&clock);
            fleet::Fleet::new(Arc::clone(&backend), &remotes, at(&clock, runs), Arc::new(move || at(&clock, runs)))
        });
        if let (Some(fleet), Some(kind)) = (&fleet, late) {
            fleet.hold(kind);
        }
        let serving: Arc<dyn ccm_core::Backend> = match &fleet {
            Some(fleet) => fleet.clone(),
            None => backend.clone(),
        };
        // On what the app itself listens to, so a remote's answer ends a wait as This Mac's does.
        let (tx, wakes) = mpsc::channel();
        serving.add_waker(Arc::new(move || {
            tx.send(()).ok();
        }));
        let windows: Vec<ccm_ui::RelaunchWindow> = relaunch
            .into_iter()
            .map(|w| {
                let to_key = |name: String| {
                    let id = SessionId::new(id_of(&ids, &name)).unwrap_or_else(|e| panic!("{e}"));
                    ccm_domain::SessionKey { machine: ccm_domain::MachineId::Local, id }
                };
                let session = w.session.map(to_key);
                let hosted = w.hosted.into_iter().map(to_key).collect();
                ccm_ui::SessionSeed { session, sidebar: w.sidebar, filters: w.filters, hosted }.envelope()
            })
            .chain(envelopes)
            .collect();
        let update = update.unwrap_or_else(|| Arc::new(ccm_ui::NoopUpdateHost));
        let app = match draw {
            Some(draw) => ccm_ui::app_with(serving, draw, update, windows),
            None => ccm_ui::app_with_update(serving, update, windows).app,
        };
        let rt = strict(app, size, dark);
        let mut app = TestApp {
            rt,
            backend,
            fleet,
            root,
            ids,
            config,
            opener,
            clock,
            runs,
            kept: Vec::new(),
            service,
            holds,
            holding: BTreeMap::new(),
            wakes,
            _config: config_dir,
            _copy: copy,
        };
        // A launch's window comes up with focus, as on the desktop; a second window has it only once a case gives it.
        app.rt.window_focus(true);
        if mounted {
            let empty = app.ids.is_empty();
            // Every answer the mount asked for (`Shared::load_once`), so none lands in a test's first single frame.
            let loaded = |rt: &Runtime<WindowShell>| {
                if !rt.state.kind().capabilities().hosts_sessions {
                    return rt.state.shared().todos_since(0).is_some();
                }
                let data = rt.state.session().data();
                let composer = data.versions.composer > 0;
                data.settings.is_some()
                    && data.versions.meta > 0
                    && data.programs.len() == 3
                    && composer
                    && (empty || !data.rows.is_empty())
            };
            app.pump_until("the session list, settings, meta and drafts", loaded);
            // The list mounts its rows past the fold over the next frames; a user's first look is at the settled view.
            app.quiet();
        }
        app
    }
}

/// What the backend's clock reads: `clock`, and the time gone by since it `runs`.
fn at(clock: &AtomicI64, runs: Option<Instant>) -> i64 {
    let gone = runs.map_or(0, |since| i64::try_from(since.elapsed().as_millis()).unwrap_or(i64::MAX));
    clock.load(Ordering::Relaxed) + gone
}

impl Default for Seed {
    fn default() -> Seed {
        Seed::new()
    }
}

impl TestApp {
    /// The app on the shared read-only layout, its session list loaded.
    pub fn read_only() -> TestApp {
        Seed::new().start()
    }

    /// The id of fixture `name`'s session.
    pub fn id(&self, name: &str) -> &str {
        id_of(&self.ids, name)
    }

    /// Fixture `name`'s session id, typed.
    pub fn sid(&self, name: &str) -> SessionId {
        SessionId::new(self.id(name)).unwrap_or_else(|e| panic!("{e}"))
    }

    /// The key of fixture `name`'s row in the session list.
    pub fn row(&self, name: &str) -> String {
        format!("session:{}", self.id(name))
    }

    /// Fixture `name`'s listed row.
    pub fn listed(&self, name: &str) -> SessionRow {
        let id = self.id(name);
        let found = self.rt.state.session().rows().iter().find(|r| r.id.as_str() == id).cloned();
        found.unwrap_or_else(|| panic!("{name} ({id}) is not listed"))
    }

    /// What the backend's clock reads.
    pub fn now_ms(&self) -> i64 {
        at(&self.clock, self.runs)
    }

    /// The service says nothing from what `hold` holds on, for as long as this app runs.
    pub fn keep(&mut self, hold: Hold) {
        self.kept.push(hold);
    }

    /// Moves the backend's clock by `ms`.
    pub fn advance_clock(&self, ms: i64) {
        self.clock.fetch_add(ms, Ordering::Relaxed);
    }

    /// Sends `text` to fixture `name`'s session from this window, as its chat box's Return does.
    pub fn send(&self, name: &str, text: &str) -> PromptId {
        self.send_in(self.rt.state.key(), name, text)
    }

    /// `send` from the window keyed `window`, which becomes the host's home.
    pub fn send_in(&self, window: &ccm_domain::WindowKey, name: &str, text: &str) -> PromptId {
        let session = self.sid(name);
        let prompt = PromptId(format!("p-{}-{}", session, self.now_ms()));
        let send = ChatCommand::Send { prompt: prompt.clone(), text: text.into(), images: Vec::new(), mode: SendMode::Queue };
        self.backend.send(Command::Chat { session, window: window.to_string(), command: send });
        prompt
    }

    /// Frames until fixture `name`'s host is live and `state`; failing, says how far its start got.
    pub fn until_host(&mut self, name: &str, state: ccm_domain::SessionState) {
        let id = self.sid(name);
        let live = |rt: &Runtime<WindowShell>| {
            rt.state.session().activity(&id).is_some_and(|a| a.phase == ccm_domain::backend::chat::HostPhase::Live && a.state == state)
        };
        if !self.try_pump_until(live) {
            panic!("no {name}'s host {state:?} within {NEVER:?}\n{}", self.host_report(&id));
        }
    }

    /// What the window holds of `id`'s host, and the last lines each replay read: a handshake (`initialize`,
    /// `get_settings`) and prompt the CLI never read put a stalled start in the host, ones it read put it in the replay.
    fn host_report(&self, id: &SessionId) -> String {
        let fold = self
            .rt
            .state
            .session()
            .data()
            .chat_of(id)
            .map(|c| format!("phase {:?}, run {:?}, exit {:?}, failure {:?}", c.phase, c.run, c.exit, c.failure));
        let mut report = format!("activity: {:?}\nfold: {}", self.rt.state.session().activity(id), fold.as_deref().unwrap_or("none"));
        let cli = self.config.path().join("cli");
        let mut logs: Vec<PathBuf> =
            std::fs::read_dir(&cli).map(|d| d.filter_map(Result::ok).map(|e| e.path()).collect()).unwrap_or_default();
        logs.retain(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("stdin-")));
        logs.sort();
        if logs.is_empty() {
            report.push_str(&format!("\nno replay read anything under {}", cli.display()));
        }
        for log in logs {
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            report.push_str(&format!("\n{} ({} lines read):", log.display(), lines.len()));
            for line in &lines[lines.len().saturating_sub(REPORT_LINES)..] {
                report.push_str(&format!("\n  {}", line.chars().take(REPORT_WIDTH).collect::<String>()));
            }
        }
        report
    }

    /// A newer reply lands in fixture `name`'s file while the app runs, as its CLI would write one, so the session reads
    /// as unread (`list::unread`). Only on a copy of the fixtures.
    pub fn land_turn(&mut self, name: &str) {
        assert!(self._copy.is_some(), "land_turn writes to the store: start the app on Seed::copy");
        let id = self.id(name).to_owned();
        let file = session_file(&self.root, &id);
        let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        let lines: Vec<serde_json::Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let parent = lines.iter().rev().find_map(|v| v["uuid"].as_str()).unwrap_or_default().to_owned();
        let Some(mut reply) = lines.iter().rev().find(|v| v["type"] == "assistant").cloned() else { panic!("{name} has no reply") };
        let now = self.now_ms();
        reply["uuid"] = format!("{:08x}-0000-4000-8000-{:012x}", now & 0xffff_ffff, now & 0xffff_ffff_ffff).into();
        reply["parentUuid"] = parent.into();
        reply["timestamp"] = fixtures::iso(now).into();
        append(&file, &format!("{reply}\n"));
        let last = |rt: &Runtime<WindowShell>| rt.state.session().rows().iter().find(|r| r.id.as_str() == id).and_then(|r| r.last_event_ms);
        self.poll_until(&format!("{name}'s newer turn"), |rt| last(rt) == Some(now));
        self.settle();
    }

    /// A prompt and `text`, its finished reply, land in fixture `name`'s file while the app runs, a minute after the last
    /// (`exchange`). Only on a copy of the fixtures.
    pub fn land_exchange(&mut self, name: &str, text: &str) {
        self.land_answer(name, None, text);
    }

    /// `land_exchange` for `prompt`, which a host here was sent, as its CLI writes it under the id it was sent with.
    pub fn land_answer(&mut self, name: &str, prompt: Option<&PromptId>, text: &str) {
        assert!(self._copy.is_some(), "land_exchange writes to the store: start the app on Seed::copy");
        self.advance_clock(60_000);
        let (id, now) = (self.id(name).to_owned(), self.now_ms());
        exchange(&self.root, &id, now, prompt, text);
        let last = |rt: &Runtime<WindowShell>| rt.state.session().rows().iter().find(|r| r.id.as_str() == id).and_then(|r| r.last_event_ms);
        self.poll_until(&format!("{name}'s newer exchange"), |rt| last(rt) == Some(now));
        let landed = |rt: &Runtime<WindowShell>| {
            let tv = rt.state.session().transcript_view();
            let open = tv.session().is_some_and(|s| s.as_str() == id);
            !open || tv.transcript().is_none_or(|t| t.branch.is_some() || t.turns.last().is_some_and(|t| t.at_ms == Some(now)))
        };
        self.pump_until(&format!("{name}'s newer exchange drawn"), landed);
        self.settle();
    }

    /// The first turn of new session `id` lands in its own file under `cwd`'s project folder, as its CLI writes it after
    /// the first prompt: fixture `inbox/dark`'s first prompt and last reply, stamped now. Frames until the list holds it.
    /// Only on a copy of the fixtures.
    pub fn land_first_turn(&mut self, id: &SessionId, cwd: &str) {
        assert!(self._copy.is_some(), "land_first_turn writes to the store: start the app on Seed::copy");
        let template = session_file(&self.root, self.id("inbox/dark"));
        let text = std::fs::read_to_string(&template).unwrap_or_else(|e| panic!("{}: {e}", template.display()));
        let lines: Vec<serde_json::Value> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        let first = |kind: &str| lines.iter().find(|v| v["type"] == kind).cloned();
        let (Some(mut prompt), Some(mut reply)) = (first("user"), lines.iter().rev().find(|v| v["type"] == "assistant").cloned()) else {
            panic!("inbox/dark has no prompt and reply")
        };
        let now = self.now_ms();
        let uuid = |n: i64| format!("{:08x}-0000-4000-8000-{:012x}", (now + n) & 0xffff_ffff, (now + n) & 0xffff_ffff_ffff);
        for (n, line) in [&mut prompt, &mut reply].into_iter().enumerate() {
            let n = i64::try_from(n).unwrap_or_default();
            line["sessionId"] = id.as_str().into();
            line["cwd"] = cwd.into();
            line["uuid"] = uuid(n).into();
            line["parentUuid"] = if n == 0 { serde_json::Value::Null } else { uuid(n - 1).into() };
            line["timestamp"] = fixtures::iso(now).into();
        }
        let dir: String = cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let file = self.root.join("claude/projects").join(dir).join(format!("{id}.jsonl"));
        std::fs::create_dir_all(file.parent().unwrap_or(&self.root)).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&file, format!("{prompt}\n{reply}\n")).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        let id = id.clone();
        self.poll_until("the new session listed", move |rt| rt.state.session().data().row(&id).is_some());
        self.settle();
    }

    /// Frames until no backend event waits and the view asks for no more. Only wakes already queued are drained: an
    /// answer the backend has not sent yet lands later, so wait for it by name (`until_shown`).
    pub fn quiet(&mut self) {
        for _ in 0..SETTLE_FRAMES * 4 {
            let woke = self.wakes.try_recv().is_ok();
            if !self.rt.frame(0.0) && !woke {
                break;
            }
        }
    }

    /// Frames until the view asks for no more (the list re-sorted, rows mounted), at most `SETTLE_FRAMES`.
    pub fn settle(&mut self) {
        for _ in 0..SETTLE_FRAMES {
            if !self.rt.frame(0.0) {
                break;
            }
        }
    }

    /// Frames until session `id` shows whole: its transcript's turns, and its chat fold from the snapshot the same press
    /// asked its host for, which the hosts thread answers apart from the transcript and may send later under load.
    pub fn until_shown(&mut self, id: &SessionId) {
        let shown = |rt: &Runtime<WindowShell>| {
            let tv = rt.state.session().transcript_view();
            tv.session() == Some(id) && !tv.turns().is_empty() && rt.state.session().data().chat_of(id).is_some()
        };
        self.pump_until(&format!("{id}'s transcript and chat"), shown);
    }

    /// Every line fixture `name`'s CLI was sent so far.
    pub fn wire(&self, name: &str) -> String {
        let log = self.config.path().join("cli").join(format!("stdin-{}.log", self.id(name)));
        std::fs::read_to_string(log).unwrap_or_default()
    }

    /// Sends fixture `name`'s live host a request that goes down its stdin after anything sent before it, and frames
    /// until its CLI has it: past this, whatever an earlier input sent is on the wire too.
    pub fn barrier(&mut self, name: &str) {
        let (session, window) = (self.sid(name), self.rt.state.key().to_string());
        let before = self.wire(name).matches("set_model").count();
        self.backend.send(Command::Chat { session, window, command: ChatCommand::SetModel { model: Some("barrier".into()) } });
        let log = self.config.path().join("cli").join(format!("stdin-{}.log", self.id(name)));
        let seen = move || std::fs::read_to_string(&log).unwrap_or_default().matches("set_model").count() > before;
        assert!(ccm_core::timing::poll_until(NEVER, seen), "{name}'s CLI never got the barrier");
    }

    /// Waits until hold `name`'s replay is there, and keeps it there until `release`.
    pub fn hold(&mut self, name: &str) {
        let fifo = self.holds.get(name).unwrap_or_else(|| panic!("no hold {name:?} in {:?}", self.holds.keys()));
        self.holding.insert(name.to_owned(), replay::at_hold(fifo));
    }

    /// Lets the replay at hold `name` go on.
    pub fn release(&mut self, name: &str) {
        assert!(self.holding.remove(name).is_some(), "hold {name:?} is not held");
    }

    /// Frames as the backend's events arrive until `done` holds, the clocks standing still: for what a timer would undo.
    pub fn until_heard(&mut self, what: &str, done: impl Fn(&Runtime<WindowShell>) -> bool) {
        let deadline = Instant::now() + NEVER;
        loop {
            self.settle();
            if done(&self.rt) {
                return;
            }
            assert!(self.wait(deadline), "no {what} within {NEVER:?}");
        }
    }

    /// Checks `done` after every frame. After `QUIET` without a backend event, all windows step to the earliest wake
    /// or wait for the backend if none is scheduled.
    pub fn pump_until(&mut self, what: &str, done: impl Fn(&Runtime<WindowShell>) -> bool) {
        assert!(self.try_pump_until(done), "no {what} within {NEVER:?}");
    }

    /// Like `pump_until`, returning false at `NEVER` so the caller can collect diagnostics before failing.
    pub fn try_pump_until(&mut self, done: impl Fn(&Runtime<WindowShell>) -> bool) -> bool {
        self.pump_within(&mut [], |rt, _| done(rt))
    }

    /// `pump_until` with `others` (windows over the same shared state) framed beside this one.
    pub fn pump_with(
        &mut self,
        others: &mut [&mut Runtime<WindowShell>],
        what: &str,
        done: impl Fn(&Runtime<WindowShell>, &[&mut Runtime<WindowShell>]) -> bool,
    ) {
        if !self.pump_within(others, done) {
            panic!("no {what} within {NEVER:?}");
        }
    }

    /// `pump_with`'s frames: true once `done` holds, false at `NEVER`.
    fn pump_within(
        &mut self,
        others: &mut [&mut Runtime<WindowShell>],
        done: impl Fn(&Runtime<WindowShell>, &[&mut Runtime<WindowShell>]) -> bool,
    ) -> bool {
        let deadline = Instant::now() + NEVER;
        let mut retried_due = vec![false; 1 + others.len()];
        loop {
            self.rt.frame(0.0);
            others.iter_mut().for_each(|rt| {
                rt.frame(0.0);
            });
            if done(&self.rt, others) {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            // The backend goes first: time moves on only once it has been quiet a moment, so a replay still writing
            // lands before any timer fires.
            if self.wakes.recv_timeout(QUIET.min(left)).is_ok() {
                continue;
            }
            let windows = std::iter::once(&self.rt).chain(others.iter().map(|rt| &**rt));
            let mut next: Option<f64> = None;
            let mut due = false;
            let mut retry = false;
            // Each window gets one zero-time retry per clock value. Keep it recorded across gaps
            // so windows taking turns waking immediately cannot starve a later timer.
            for (rt, retried) in windows.zip(&mut retried_due) {
                let Some(wake) = rt.wake_deadline() else { continue };
                let delay = wake - rt.clock;
                if delay <= 0.0 {
                    due = true;
                    retry |= !*retried;
                    *retried = true;
                } else {
                    next = Some(next.map_or(delay, |t| t.min(delay)));
                }
            }
            if retry {
                continue;
            }
            retried_due.fill(false);
            let step = match next {
                Some(delay) => delay,
                // A recurring immediate wake can hide later timers in the same window.
                None if due => WAKE_STEP.as_secs_f64(),
                None => {
                    if !self.wait(deadline) {
                        return false;
                    }
                    continue;
                }
            };
            self.rt.frame(step);
            others.iter_mut().for_each(|rt| {
                rt.frame(step);
            });
            // One that runs with the wall's times a service that no frame hurries.
            if self.runs.is_none() {
                self.advance_clock((step * 1_000.0).round() as i64);
            }
            if done(&self.rt, others) {
                return true;
            }
        }
    }

    /// Blocks until the backend has events for the window (a frame takes them); false at `deadline`.
    pub fn wait(&self, deadline: Instant) -> bool {
        self.wakes.recv_timeout(deadline.saturating_duration_since(Instant::now())).is_ok()
    }

    /// Re-reads the store now (the poller has no timer here), then runs frames until `done` holds.
    pub fn poll_until(&mut self, what: &str, done: impl Fn(&Runtime<WindowShell>) -> bool) {
        self.backend.poll_now();
        self.pump_until(what, done);
    }

    /// A second window over this app's shared state, as ⌘N builds it, run beside it in its own runtime.
    pub fn second_window(&self, session: Option<SessionId>) -> (ccm_domain::WindowKey, Runtime<WindowShell>) {
        self.sibling(ccm_ui::WindowSpawn::showing(session))
    }

    pub fn sibling(&self, spawn: ccm_ui::WindowSpawn) -> (ccm_domain::WindowKey, Runtime<WindowShell>) {
        let (w, h) = spawn.kind().capabilities().default_size;
        let (key, app) = ccm_ui::another_kind(self.rt.state.shared(), spawn);
        let mut rt = strict(app, (w as f32, h as f32), true);
        rt.frame(0.0);
        rt.frame(0.0);
        (key, rt)
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        self.backend.shutdown();
    }
}

/// Appends a prompt (`sent`'s own line, when given) and `text`, its finished reply, to session `id`'s file under `root`,
/// both written at `at_ms`.
pub fn exchange(root: &Path, id: &str, at_ms: i64, sent: Option<&PromptId>, text: &str) {
    let file = session_file(root, id);
    let old = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let last = old.lines().rev().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).find(|v| v["uuid"].is_string());
    let Some(last) = last else { panic!("{id} holds no turn") };
    let uuid = |n: u32| format!("{:08x}-{n:04}-4000-8000-{:012x}", at_ms & 0xffff_ffff, at_ms & 0xffff_ffff_ffff);
    let prompt = sent.map_or_else(|| uuid(1), |p| p.0.clone());
    let line = |uuid: &str, parent: serde_json::Value, kind: &str, message: serde_json::Value| {
        serde_json::json!({
            "type": kind, "uuid": uuid, "parentUuid": parent, "sessionId": id, "cwd": last["cwd"], "isSidechain": false,
            "timestamp": fixtures::iso(at_ms), "userType": "external", "version": last["version"], "message": message,
        })
    };
    let asked = line(&prompt, last["uuid"].clone(), "user", serde_json::json!({ "role": "user", "content": "And then?" }));
    let said = serde_json::json!({
        "id": format!("msg_{at_ms}"), "type": "message", "role": "assistant", "model": "claude-opus-5-5", "stop_reason": "end_turn",
        "content": [{ "type": "text", "text": text }], "usage": { "input_tokens": 1_000, "output_tokens": 40 },
    });
    append(&file, &format!("{asked}\n{}\n", line(&uuid(2), prompt.as_str().into(), "assistant", said)));
}

/// Moves session `id`'s file under `root` to the folder `cwd` (made on disk), as if it had been run there: a second
/// checkout of a project, say. For `Seed::copy`'s `prepare`.
pub fn relocate(root: &Path, id: &str, cwd: &Path) {
    let from = session_file(root, id);
    let text = std::fs::read_to_string(&from).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
    let old = text.lines().find_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()?["cwd"].as_str().map(str::to_owned));
    let Some(old) = old else { panic!("{} names no cwd", from.display()) };
    std::fs::create_dir_all(cwd).unwrap_or_else(|e| panic!("{}: {e}", cwd.display()));
    let moved = text.replace(&format!("\"cwd\":\"{old}\""), &format!("\"cwd\":\"{}\"", cwd.display()));
    let dir: String = cwd.display().to_string().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let to = root.join("claude/projects").join(dir).join(format!("{id}.jsonl"));
    std::fs::create_dir_all(to.parent().unwrap_or(root)).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(&to, moved).unwrap_or_else(|e| panic!("{}: {e}", to.display()));
    let modified = std::fs::metadata(&from).and_then(|m| m.modified()).unwrap_or_else(|e| panic!("{e}"));
    std::fs::File::options().write(true).open(&to).and_then(|f| f.set_modified(modified)).unwrap_or_else(|e| panic!("{e}"));
    std::fs::remove_file(&from).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
}

fn id_of<'a>(ids: &'a Ids, name: &str) -> &'a str {
    ids.get(name).unwrap_or_else(|| panic!("no fixture session {name:?} in {:?}", ids.keys()))
}

fn temp_root() -> (tempfile::TempDir, PathBuf) {
    let copy = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let root = copy.path().canonicalize().unwrap_or_else(|e| panic!("canonicalize: {e}"));
    (copy, root)
}

/// `app` in a window `size` big whose system appearance is dark or light; a paint a release build would have copied
/// stale panics, naming the subtree.
fn strict(app: App<WindowShell>, size: (f32, f32), dark: bool) -> Runtime<WindowShell> {
    let mut rt = app.headless_runtime(size, Env::new(dark, SCALE));
    rt.set_paint_keep_strict(true);
    rt
}

struct SharedLayout {
    root: PathBuf,
    ids: Ids,
    caches: Caches,
    _lock: std::fs::File,
}

static SHARED: OnceLock<SharedLayout> = OnceLock::new();
static SHARED_LONG: OnceLock<SharedLayout> = OnceLock::new();

extern "C" fn remove_shared_layouts() {
    if let Some(s) = SHARED.get() {
        remove_shared(&s.root);
    }
    if let Some(s) = SHARED_LONG.get() {
        remove_shared(&s.root);
    }
}

fn register_atexit() {
    static REGISTERED: OnceLock<()> = OnceLock::new();
    REGISTERED.get_or_init(|| {
        // SAFETY: registers a plain function with no arguments; it only reads set OnceLocks.
        unsafe { libc::atexit(remove_shared_layouts) };
    });
}

/// A read-only layout shared by every read-only app in this process, under `CARGO_TARGET_TMPDIR`, with a pre-warmed
/// discovery cache (`discover-cache.db`) so tests skip re-parsing every fixture JSONL file on startup. Its `.lock` stays
/// locked while this process lives, and `atexit` removes it as the test binary exits, passing or failing.
fn init_shared(include_long: bool) -> SharedLayout {
    let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("{}: {e}", parent.display()));
    for old in std::fs::read_dir(parent).into_iter().flatten().filter_map(Result::ok) {
        let gone = std::fs::File::open(old.path().join(".lock")).is_ok_and(|lock| lock.try_lock().is_ok());
        if old.file_name().to_string_lossy().starts_with("ccm-fixtures-") && gone {
            remove_shared(&old.path());
        }
    }
    let dir = tempfile::Builder::new().prefix("ccm-fixtures-").tempdir_in(parent).unwrap_or_else(|e| panic!("tempdir: {e}"));
    let root = dir.keep().canonicalize().unwrap_or_else(|e| panic!("canonicalize: {e}"));
    let lock = claim(&root);
    let mut ids = fixtures::lay_out(&root);
    opencode::switch_off(&root);
    let caches = warm(&root, &mut ids, include_long);
    // Every test reads this layout at once: one that wrote to it (a replay's `--append`, a fork) would change what
    // the others read, so its store is read-only and such a write fails where it happens. Write through `Seed::copied`.
    for store in STORES {
        set_tree(&root.join(store), 0o555, 0o444);
    }
    register_atexit();
    SharedLayout { root, ids, caches, _lock: lock }
}

/// `root`'s `.lock`, locked before any other process's sweep can open it: made under a name the sweep never opens and
/// renamed into place locked. A sweep that took it between its creation and its lock would remove the layout while
/// this process lays it out, where APFS fails the next `mkdir` with EINVAL (kb `macos/apfs-mkdir-einval-removed-dir`).
fn claim(root: &Path) -> std::fs::File {
    let (new, lock_path) = (root.join(".lock.new"), root.join(".lock"));
    let lock = std::fs::File::create(&new).unwrap_or_else(|e| panic!("{}: {e}", new.display()));
    lock.try_lock().unwrap_or_else(|e| panic!("{}: {e}", new.display()));
    std::fs::rename(&new, &lock_path).unwrap_or_else(|e| panic!("{}: {e}", lock_path.display()));
    lock
}

#[derive(Clone)]
struct Caches {
    cache_db: PathBuf,
    open_cache: Arc<OpenCache>,
}

/// The shared layout's OnceLock prevents concurrent first opens from parsing the same transcript.
/// A private copy warms its own files because even one cold open can exhaust the 20s UI wait under load.
fn warm(root: &Path, ids: &mut Ids, long: bool) -> Caches {
    let generated = long.then(|| long_session(root, 2_000));
    let cache_dir = root.join("cache");
    let open_cache = Arc::new(OpenCache::new());
    let roots = Roots { claude: Some(root.join("claude")), agy: Some(agy_store(&root.join("agy-home"))), ..Roots::default() };
    let store = SessionStore::new(roots, DiscoverCache::from_dir(Some(cache_dir.clone()))).with_open_cache(Arc::clone(&open_cache));
    let found = store.discover().unwrap_or_else(|e| panic!("warming discovery: {e}"));
    if let Some(id) = generated {
        let row = found.rows.iter().find(|r| r.id.as_str() == id).unwrap_or_else(|| panic!("missing {id}: {:?}", found.warnings));
        store.open(&SessionFile::from(row), None, Generating::Draw).unwrap_or_else(|e| panic!("warming {id}: {e}"));
        ids.insert("long".into(), id);
    }
    // Dropping the store checkpoints the WAL before the database is copied into each app's config directory.
    Caches { cache_db: cache_dir.join("discover-cache.db"), open_cache }
}

/// The shared layout's session stores, read-only while tests run.
const STORES: [&str; 2] = ["claude", "agy-home"];

/// Sets every folder under `root` (itself included) to `dirs` and every file to `files`.
fn set_tree(root: &Path, dirs: u32, files: u32) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = std::fs::symlink_metadata(root) else { return };
    if meta.is_dir() {
        // Opened for listing before the folder loses its write bit, and given it back before its entries change.
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o755)).ok();
        for entry in std::fs::read_dir(root).into_iter().flatten().filter_map(Result::ok) {
            set_tree(&entry.path(), dirs, files);
        }
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(dirs)).ok();
    } else if meta.is_file() {
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(files)).ok();
    }
}

/// A shared layout, its stores made writable again so it can go.
fn remove_shared(root: &Path) {
    for store in STORES {
        set_tree(&root.join(store), 0o755, 0o644);
    }
    std::fs::remove_dir_all(root).ok();
}

/// `Seed::copied`'s preparer: the copy stays as laid out.
fn as_laid_out(_: &Path, _: &mut Ids) {}
