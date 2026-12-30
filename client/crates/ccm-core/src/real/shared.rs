//! The state the worker, the poller and the followers share, and what it is built from.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use ccm_domain::Provider;
use ccm_domain::backend::settings::Config;

use crate::Event;
use crate::driver::DriverFactory;
use crate::hosts::{Cli, Clis, Clock, EventSink, HostStores, Hosts, Launch};
use crate::outbox::Outbox;
use crate::persist::{
    ComposerStore, ConfigStore, InfoStore, MediaStore, MetaStore, Opener, ParentsStore, PendingStore, ReturnedStore, StatusPublisher,
};
use crate::session_lock::LockDir;
use crate::store::{DiscoverCache, Roots, Store, branch_of};
use crate::util::lock;

use super::automations::Automations;
use super::catalog::Catalog;
use super::client::Shared;
use super::config::RealConfig;
use super::engine::HostBatch;
use super::media::MediaJob;
use super::poller::Status;
use super::programs::{Programs, RealFactory, STORE_ROOTS, scrubbed};
use super::projects::{self, Projects};
use super::watch::{HostWatch, Wake};
use super::zone::OffsetAt;
use std::sync::Weak;

pub(super) struct Runtime {
    pub(super) broadcast: Arc<Outbox>,
    pub(super) clients: Mutex<Vec<Weak<Shared>>>,
    pub(super) titles: Mutex<std::collections::BTreeMap<ccm_domain::SessionId, super::worker::Title>>,
    pub(super) pending_work: std::sync::atomic::AtomicUsize,
    pub(super) wake: crate::Waker,
    pub(super) store: Store,
    pub(super) hosts: Hosts,
    pub(super) parents: ParentsStore,
    pub(super) meta: MetaStore,
    pub(super) media: MediaStore,
    pub(super) media_jobs: Sender<MediaJob>,
    pub(super) composer: ComposerStore,
    /// A new key may appear in a draft reply only after SessionRekeyed is queued.
    pub(super) composer_keys: Mutex<std::collections::BTreeMap<String, String>>,
    pub(super) returned: ReturnedStore,
    pub(super) pending: PendingStore,
    pub(super) projects: Projects,
    pub(super) todos: super::todos::Todos,
    pub(super) automations: Automations,
    pub(super) settings: ConfigStore,
    /// The settings last loaded or saved.
    pub(super) config: Mutex<Config>,
    pub(super) programs: Arc<Programs>,
    pub(super) opener: Arc<dyn Opener>,
    pub(super) catalog: Catalog,
    pub(super) watch: Arc<HostWatch>,
    pub(super) tick_lock: Mutex<()>,
    pub(super) status: Mutex<Status>,
    pub(super) offset_at: OffsetAt,
    pub(super) clock: Clock,
    /// `shutdown` began: nothing new is read or published.
    pub(super) stopping: AtomicBool,
    /// The queue the hosts' events wait in until observed, for a barrier behind them.
    pub(super) host_events: Sender<HostBatch>,
    /// The providers whose account limits are being fetched.
    pub(super) usage: Mutex<std::collections::BTreeSet<Provider>>,
}

impl Shared {
    /// Builds everything without touching disk or starting a process; `init` (on the worker) reads what it needs.
    pub(super) fn new(
        cfg: RealConfig,
        poller: Sender<Wake>,
        host_events: Sender<HostBatch>,
        media_jobs: Sender<MediaJob>,
        factory: Option<Arc<dyn DriverFactory>>,
        owner: &str,
        wake: crate::Waker,
    ) -> Shared {
        let sink: EventSink = {
            let (events, wake) = (host_events.clone(), wake.clone());
            Arc::new(move |batch| {
                events.send(HostBatch::Events(batch)).ok();
                wake();
            })
        };
        let outbox = Arc::new(Outbox::default());
        outbox.add_waker(wake.clone());
        let watch = Arc::new(HostWatch::new(poller, Arc::clone(&cfg.clock)));
        let programs = programs(&cfg);
        let returned = ReturnedStore::new(cfg.config_dir.returned_json());
        let pending = PendingStore::new(cfg.config_dir.pending_json());
        let stores = HostStores {
            returned: Arc::new(returned.clone()),
            pending: Arc::new(pending.clone()),
            infos: Arc::new(InfoStore::with_fallback(cfg.config_dir.chat_info_json(), cfg.config_dir.rune_chat_info_json())),
            branch_of: Arc::new(branch_of),
            moved_to: projects::moved_to(&cfg.config_dir),
            clock: Arc::clone(&cfg.clock),
        };
        let factory = factory
            .unwrap_or_else(|| Arc::new(RealFactory { programs: Arc::clone(&programs), clis: Clis { clock: Arc::clone(&cfg.clock) } }));
        let hosts = Hosts::new(factory, launch(&cfg, owner), sink, stores);
        hosts.use_registry(claude_code_manager_core::registry::RegistryStore::new(cfg.config_dir.path()));
        let roots = Roots {
            claude: Some(cfg.claude_root.clone()),
            agy: Some(cfg.agy_root.clone()),
            codex: Some(cfg.codex_root.clone()),
            opencode: cfg.opencode.clone(),
        };
        let cache = cfg.cache_dir.as_deref().map_or_else(DiscoverCache::in_memory, DiscoverCache::in_dir);
        let store = match cfg.open_cache {
            Some(open_cache) => Store::new(roots, cache).with_open_cache(open_cache),
            None => Store::new(roots, cache),
        };
        let runtime = Arc::new(Runtime {
            broadcast: outbox.clone(),
            clients: Mutex::default(),
            titles: Mutex::default(),
            pending_work: Default::default(),
            wake,
            store,
            hosts,
            parents: ParentsStore::new(cfg.config_dir.spawn_parents_json()),
            meta: MetaStore::new(cfg.config_dir.meta_json()),
            media: MediaStore::new(cfg.config_dir.media_dir()),
            media_jobs,
            composer_keys: Mutex::default(),
            composer: ComposerStore::new(cfg.config_dir.composer_json()),
            returned,
            pending,
            projects: Projects::new(&cfg.config_dir),
            todos: super::todos::Todos::new(&cfg.config_dir),
            automations: Automations::new(&cfg.config_dir),
            settings: ConfigStore::new(cfg.config_dir.config_json()),
            config: Mutex::new(Config::default()),
            programs,
            opener: cfg.opener,
            catalog: Catalog::default(),
            watch,
            tick_lock: Mutex::new(()),
            status: Mutex::new(Status::new(
                StatusPublisher::new(cfg.config_dir.status_json(cfg.dev_build)),
                cfg.config_dir.path().join("viewed.json"),
            )),
            offset_at: cfg.local_offset,
            clock: cfg.clock,
            stopping: AtomicBool::new(false),
            host_events,
            usage: Mutex::default(),
        });
        Shared::over(runtime, outbox, true)
    }

    /// The worker's first job: the login environment (asked once, off the hosts' lock), the settings, the meta sweep, the
    /// prompts a crashed run left pending handed back (before any send can write more) and the cached chat info.
    pub(super) fn init(&self) {
        lock(&self.status).load();
        self.programs.login.vars();
        self.use_settings(self.settings.load());
        if let Err(err) = self.meta.startup_sweep() {
            eprintln!("ccm-core: sweeping {}: {err}", self.meta.path().display());
        }
        if let Err(err) = self.pending.recover(&self.returned, &self.composer, self.now_ms()) {
            eprintln!("ccm-core: recovering {}: {err}", self.pending.path().display());
        }
        self.hosts.load_infos();
        self.media_jobs.send(MediaJob::Sweep).ok();
        self.watch.wake(Wake::Poke);
    }

    /// Makes `config` the settings every later host start and status pass reads.
    pub(super) fn use_settings(&self, config: Config) {
        self.hosts.configure(|launch| configure(&self.programs, launch, &config));
        *lock(&self.config) = config;
    }

    pub(super) fn config(&self) -> Config {
        lock(&self.config).clone()
    }

    pub(super) fn now_ms(&self) -> i64 {
        (self.clock)()
    }

    pub(super) fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    /// Waits until every host event queued before now has been observed (a closed host's `Exit` among them), until
    /// `deadline`; false when it passed or nothing observes the queue any more.
    pub(super) fn host_barrier(&self, deadline: std::time::Instant) -> bool {
        let (ack, observed) = std::sync::mpsc::channel();
        if self.host_events.send(HostBatch::Barrier(ack)).is_err() {
            return false;
        }
        (self.wake)();
        observed.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())).is_ok()
    }

    pub(super) fn push(&self, events: impl IntoIterator<Item = Event>) {
        self.outbox.push(events);
    }

    pub(super) fn failed(&self, what: &str, error: impl Into<String>) {
        self.push([Event::Failed { what: what.to_owned(), error: error.into() }]);
    }
}

/// How a refusal in another process names a session this app hosts (`session_lock::LockDir::owner`).
pub const APP_OWNER: &str = "Claude Code Manager";

/// A host manager's makings for a client with no windows (the `ccm session` daemon), made as the app's own are: the
/// factory that finds and starts each CLI, and the launch its hosts start from.
pub struct HostKit {
    pub factory: Arc<dyn DriverFactory>,
    pub launch: Launch,
}

/// `cfg`'s factory and launch under `settings` (`config.json`'s `sessions`), taking session locks as `owner`.
pub fn host_kit(cfg: &RealConfig, settings: &Config, owner: &str) -> HostKit {
    let programs = programs(cfg);
    let mut launch = launch(cfg, owner);
    configure(&programs, &mut launch, settings);
    HostKit { factory: Arc::new(RealFactory { programs, clis: Clis { clock: Arc::clone(&cfg.clock) } }), launch }
}

fn programs(cfg: &RealConfig) -> Arc<Programs> {
    Arc::new(Programs {
        claude: cfg.claude_binary.clone(),
        claude_path: Mutex::default(),
        agy: Mutex::new(String::new()),
        codex: Mutex::new(String::new()),
        opencode: Mutex::new(String::new()),
        agy_home: cfg.agy_home.clone(),
        opencode_home: cfg.opencode.clone(),
        home: cfg.home.clone(),
        login: Arc::clone(&cfg.login_env),
    })
}

/// What `settings` changes in how CLIs start: each one's binary, permissions and modes, Claude's bypass.
fn configure(programs: &Programs, launch: &mut Launch, settings: &Config) {
    lock(&programs.claude_path).clone_from(&settings.sessions.claude_binary_path);
    *lock(&programs.agy) = settings.sessions.agy.binary_path.clone();
    *lock(&programs.codex) = settings.sessions.codex.binary_path.clone();
    *lock(&programs.opencode) = settings.sessions.opencode.binary_path.clone();
    launch.claude_skip_permissions = settings.sessions.even_more_dangerously_skip_permissions;
    launch.agy_config = settings.sessions.agy.clone();
    launch.codex_config = settings.sessions.codex.clone();
    launch.opencode_config = settings.sessions.opencode.clone();
}

/// Workers inherit configuration and get their own store roots and sandbox settings.
fn launch(cfg: &RealConfig, owner: &str) -> Launch {
    let inherited = std::env::vars_os().filter_map(|(k, _)| k.into_string().ok());
    let (agy_settings, inherited): (Vec<_>, Vec<_>) = inherited.partition(|key| key.starts_with("AGY_CLI_"));
    let mut env_remove = scrubbed(inherited);
    // Nested ccm commands run in the project. Only explicit overrides travel with them, so a default Agy store stays implicit.
    let mut env = Vec::new();
    for (key, resolved) in STORE_ROOTS {
        if std::env::var_os(key).is_none_or(|v| v.is_empty()) {
            continue;
        }
        if let Some(path) = resolved(cfg) {
            env.push((key.to_owned(), path.display().to_string()));
        } else {
            env_remove.push(key.to_owned());
        }
    }
    let cli = |provider: Provider| {
        let mut remove = env_remove.clone();
        // A sandbox that supplies HOME directly relies on Agy inheriting its file-token setting.
        if provider != Provider::Agy {
            remove.extend(agy_settings.iter().cloned());
        }
        Cli { program: provider.as_str().into(), args: Vec::new(), env: env.clone(), env_remove: remove }
    };
    let mut agy = cli(Provider::Agy);
    if cfg.agy_sandboxed() {
        agy.env.push((crate::agy::FORCE_FILE_TOKEN_STORAGE_ENV.into(), "1".into()));
    }
    Launch {
        shims: cfg.shims.clone(),
        claude: cli(Provider::Claude),
        agy,
        codex: cli(Provider::Codex),
        opencode: cli(Provider::OpenCode),
        claude_root: cfg.claude_root.clone(),
        claude_config_dir: cfg.claude_config_dir.clone(),
        claude_skip_permissions: Config::default().sessions.even_more_dangerously_skip_permissions,
        // A copy refused agy never starts it, so the home stays unset.
        agy_home: cfg.agy_home.clone().unwrap_or_default(),
        agy_config: Config::default().sessions.agy,
        codex_home: cfg.codex_root.clone(),
        codex_config: Config::default().sessions.codex,
        home: cfg.home.clone(),
        opencode_home: cfg.opencode.clone(),
        opencode_config: Config::default().sessions.opencode,
        meta: Some(cfg.config_dir.meta_json()),
        confine: cfg.live.clone(),
        locks: Some(LockDir { dir: cfg.config_dir.locks_dir(), owner: owner.to_owned() }),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::agy::FORCE_FILE_TOKEN_STORAGE_ENV;
    use crate::hosts::wall_clock;
    use crate::persist::{ConfigDir, RecordingOpener};
    use crate::real::LoginEnv;

    fn cfg_with(home: Option<&str>, agy_home: Result<&str, &str>) -> RealConfig {
        RealConfig {
            claude_root: PathBuf::from("/nohome/u/.claude"),
            claude_config_dir: None,
            agy_root: PathBuf::from("/nohome/u/.gemini/antigravity-cli"),
            codex_root: PathBuf::from("/nohome/u/.codex"),
            opencode: None,
            agy_home: agy_home.map(PathBuf::from).map_err(str::to_owned),
            config_dir: ConfigDir::new("/nohome/u/.config/ccm"),
            cache_dir: None,
            open_cache: None,
            claude_binary: None,
            home: home.map(PathBuf::from),
            login_env: Arc::new(LoginEnv::with_path(None)),
            opener: Arc::new(RecordingOpener::new()),
            dev_build: false,
            local_offset: Arc::new(|_| 0),
            clock: wall_clock(),
            poll_interval: None,
            shims: None,
            live: None,
        }
    }

    fn launch_for(cfg: &RealConfig) -> Launch {
        launch(cfg, APP_OWNER)
    }

    #[test]
    fn sandboxed_agy_home_forces_file_token_storage() {
        let force = (FORCE_FILE_TOKEN_STORAGE_ENV.to_owned(), "1".to_owned());
        let sandboxed = launch_for(&cfg_with(Some("/nohome/u"), Ok("/tmp/sandbox-agy")));
        assert!(sandboxed.agy.env.contains(&force), "sandbox home bypasses macOS Keychain: {:?}", sandboxed.agy.env);
        let no_home = launch_for(&cfg_with(None, Ok("/tmp/sandbox-agy")));
        assert!(no_home.agy.env.contains(&force), "missing user HOME also bypasses Keychain: {:?}", no_home.agy.env);
        let own = launch_for(&cfg_with(Some("/nohome/u"), Ok("/nohome/u")));
        assert!(!own.agy.env.contains(&force), "the user's own home keeps Keychain sign-in: {:?}", own.agy.env);
        let refused = launch_for(&cfg_with(Some("/nohome/u"), Err("refused")));
        assert!(!refused.agy.env.contains(&force));
    }

    #[test]
    fn a_host_kit_starts_clis_as_the_app_does_under_the_users_settings() {
        let mut settings = Config::default();
        settings.sessions.agy.auto_approve = !settings.sessions.agy.auto_approve;
        settings.sessions.codex.binary_path = "/opt/codex".into();
        let cfg = cfg_with(Some("/nohome/u"), Ok("/nohome/u"));
        let kit = host_kit(&cfg, &settings, "the ccm session daemon");
        assert_eq!(kit.launch.agy_config, settings.sessions.agy);
        let locks = kit.launch.locks.unwrap_or_else(|| panic!("a kit takes session locks"));
        assert_eq!((locks.dir, locks.owner.as_str()), (PathBuf::from("/nohome/u/.config/ccm/locks"), "the ccm session daemon"));
        assert_eq!(launch_for(&cfg).locks.map(|l| l.owner), Some(APP_OWNER.to_owned()), "the app's own hosts lock as the app");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_missing_clis_advice_follows_where_the_path_came_from_whoever_owns_the_hosts() {
        let advice = |login: LoginEnv| {
            let cfg = RealConfig { login_env: Arc::new(login), ..cfg_with(Some("/nohome/u"), Ok("/nohome/u")) };
            let programs = programs(&cfg);
            *lock(&programs.codex) = "/nohome/codex".into();
            let [_, codex, _] = programs.found();
            let ccm_domain::Event::Program { found: Err(why), .. } = codex else { panic!("{codex:?}") };
            why
        };
        let desktop = advice(LoginEnv::probing(|| Some(vec![("PATH".into(), "/nohome/bin".into())])));
        assert!(desktop.contains("Settings → Sessions"), "a daemon started for the app asks the login shell: {desktop}");
        let terminal = advice(LoginEnv::with_path(Some("/nohome/bin".into())));
        assert!(!terminal.contains("Settings"), "one a terminal started keeps that terminal's PATH: {terminal}");
    }
}
