//! The daemon (`ccm _daemon`): one per runtime dir, on a Unix socket only its user can reach. It hosts sessions through
//! ccm-core's `Hosts` with the CLIs and settings the app uses, runs every verb through the pure `machine`, keeps a
//! journal so a stopped daemon's sessions still list, and exits on its own a minute after its last host or once its socket
//! file is gone.

mod conn;
pub mod disk;
mod endpoint;
pub mod host;
mod queues;
mod run;
#[cfg(test)]
mod tests;
mod ui;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

use ccm_core::driver::DriverFactory;

use ccm_core::persist::ConfigDir;
use ccm_core::real::{EnvRoots, HostEngine, LoginEnv, RealConfig, os_offset_at};

use crate::clock::Clock;
use crate::config::OrchConfig;
use crate::journal::Journal;
use crate::machine::Machine;

pub use conn::Msg;
use endpoint::{Acceptor, Endpoint};

/// A running daemon: its loop's thread, joined once it exits.
pub struct Handle {
    control: Sender<Msg>,
    thread: JoinHandle<Result<(), String>>,
    pub socket: PathBuf,
}

impl Handle {
    /// Blocks until the daemon has exited.
    pub fn join(self) -> Result<(), String> {
        self.thread
            .join()
            .map_err(|_| "the daemon loop panicked".to_owned())?
    }

    /// An embedding owner can end the daemon without waiting for its idle deadline.
    pub fn shutdown(self) -> Result<(), String> {
        self.control.send(Msg::Shutdown).ok();
        self.join()
    }

    pub fn finished(&self) -> bool {
        self.thread.is_finished()
    }
}

/// Starts a daemon on `cfg` with `clock`; `factory` replaces the real CLIs (a test's scripted drivers). Returns once
/// the socket is bound and the journal recovered, so a client can connect at once.
pub fn start(
    cfg: OrchConfig,
    clock: Arc<dyn Clock>,
    factory: Option<Arc<dyn DriverFactory>>,
) -> Result<Handle, String> {
    start_inner(cfg, clock, factory, None)
}

#[cfg(debug_assertions)]
pub fn start_isolated(
    mut cfg: OrchConfig,
    clock: Arc<dyn Clock>,
    factory: Option<Arc<dyn DriverFactory>>,
    sandbox: crate::scheduler::Sandbox,
) -> Result<Handle, String> {
    cfg.custom_roots = true;
    cfg.timers.persist = true;
    start_inner(cfg, clock, factory, Some(sandbox))
}

fn start_inner(
    mut cfg: OrchConfig,
    clock: Arc<dyn Clock>,
    factory: Option<Arc<dyn DriverFactory>>,
    sandbox: Option<crate::scheduler::Sandbox>,
) -> Result<Handle, String> {
    cfg.check_socket()?;
    cfg.prepare_runtime()?;
    let held = crate::lock::daemon(&cfg)?;
    let (runtime_dir, socket) = (cfg.runtime_dir.clone(), cfg.socket());
    // The lock is ours, so a socket file left here is a dead daemon's.
    std::fs::remove_file(&socket).ok();

    let login = Arc::new(login(&cfg));
    if cfg.desktop {
        cfg.use_login(login.vars(), |key| std::env::var_os(key))?;
    }
    let (tx, rx) = channel::<Msg>();
    let wake = tx.clone();
    let time = clock.clone();
    let mut real = real(
        &cfg,
        login.clone(),
        Arc::new(move || i64::try_from(time.epoch_ms()).unwrap_or(i64::MAX)),
    );
    real.local_offset = os_offset_at();
    if factory.is_none() {
        real.shims = Some(ccm_core::shim::ShimConfig {
            exe: match &cfg.shim_exe {
                Some(path) => path.clone(),
                None => std::env::current_exe().map_err(|e| format!("locating ccm: {e}"))?,
            },
            dir: cfg.runtime_dir.join("shims"),
            idle_ttl: std::time::Duration::from_millis(cfg.timers.idle_ttl_ms),
        });
        real.cache_dir = Some(cfg.state_dir.join("cache"));
        real.poll_interval = Some(ccm_core::timing::DISCOVERY_POLL);
        real.opener = Arc::new(ccm_core::persist::ZedOpener::new(
            cfg.home.clone(),
            real.login_env.path(),
        ));
    }
    let scheduler_wake = tx.clone();
    let engine = HostEngine::daemon(
        real,
        factory,
        crate::lock::OWNER,
        Arc::new(move || drop(wake.send(Msg::Wake))),
    )?;
    let archive = cfg.clone();
    engine.set_archive_reserver(Box::new(move |workspace| {
        let lease = crate::client::reserve_workspace(&archive, workspace, None)?;
        Ok(Box::new(lease))
    }))?;
    let hello = ui::identity(&cfg, &engine)?;
    let changed = engine.automations_changed();
    let opts = crate::scheduler::Options {
        login,
        wake: Arc::new(move || {
            changed();
            scheduler_wake.send(Msg::Wake).ok();
        }),
        sandbox,
    };
    let scheduler =
        crate::scheduler::Scheduler::start(&cfg, clock.clone(), engine.hosts().clone(), opts);
    engine.set_automation_runner(scheduler.runner())?;
    let host = host::Host::new(engine);
    let ticks = tx.clone();
    clock.on_advance(Box::new(move || drop(ticks.send(Msg::Wake))));
    let journal = Journal::new(&cfg.state_dir);
    let now = clock.now();
    let machine = Machine::new(cfg.timers, cfg.build_id.clone(), now);
    let mut daemon = run::Daemon::new(
        cfg,
        clock.clone(),
        machine,
        scheduler,
        host,
        journal,
        held,
        tx.clone(),
    );
    daemon.startup()?;
    let (endpoint, acceptor) = Endpoint::bind(&runtime_dir, socket.clone())
        .map_err(|e| format!("could not listen on {}: {e}", socket.display()))?;

    let accepting = accept_thread(acceptor, tx.clone(), hello, clock)?;
    daemon.listening = Some((endpoint, accepting));
    let thread = std::thread::Builder::new()
        .name("ccm-orch-daemon".into())
        .spawn(move || critical(|| daemon.run(&rx)))
        .map_err(|e| format!("could not start the daemon's loop: {e}"))?;
    Ok(Handle {
        control: tx,
        thread,
        socket,
    })
}

/// The production daemon: the real CLIs on the system clock. `ready` hears whether the socket is up before the loop
/// runs, so the client that started it can connect at once.
pub fn serve(cfg: OrchConfig, ready: impl FnOnce(Result<(), &str>)) -> Result<(), String> {
    match start(cfg, Arc::new(crate::clock::SystemClock::new()), None) {
        Ok(handle) => {
            ready(Ok(()));
            handle.join()
        }
        Err(why) => {
            ready(Err(&why));
            Err(why)
        }
    }
}

/// `serve` for a daemon a client started (`client::spawn_daemon`): it says `client::READY` (or `client::FAILED` and
/// why) on stdout, then points stdout at /dev/null, so the client can hang up without a later write killing the daemon.
pub fn serve_detached(cfg: OrchConfig) -> Result<(), String> {
    serve(cfg, |ready| {
        match ready {
            Ok(()) => println!("{}", crate::client::READY),
            Err(why) => println!("{}{why}", crate::client::FAILED),
        }
        detach_stdout();
    })
}

fn detach_stdout() {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    std::io::stdout().flush().ok();
    if let Ok(null) = std::fs::OpenOptions::new().write(true).open("/dev/null") {
        // SAFETY: dup2(2) onto stdout's descriptor from one `null` owns for the call; no Rust handle owns fd 1.
        unsafe { libc::dup2(null.as_raw_fd(), libc::STDOUT_FILENO) };
    }
}

// Neither critical thread can serve alone. Exit before dropping the engine can block on its workers.
fn critical<T>(run: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
        .unwrap_or_else(|_| std::process::exit(1))
}

fn accept_thread(
    acceptor: Acceptor,
    tx: Sender<Msg>,
    hello: ccm_domain::backend::wire::Welcome,
    clock: Arc<dyn Clock>,
) -> Result<JoinHandle<()>, String> {
    std::thread::Builder::new()
        .name("ccm-orch-accept".into())
        .spawn(move || critical(|| conn::accept(&acceptor, &tx, &hello, &clock)))
        .map_err(|e| format!("could not start the daemon's accept thread: {e}"))
}

/// Where the CLIs' environment comes from: the login shell for a daemon the desktop started, else this process's PATH.
fn login(cfg: &OrchConfig) -> LoginEnv {
    if !cfg.desktop {
        return LoginEnv::with_path(cfg.path.clone());
    }
    let login = LoginEnv::login_shell();
    if login.path().is_some() {
        return login;
    }
    // Still the desktop's lookup, so a missing CLI gets the app's advice.
    let path = cfg.path.clone();
    LoginEnv::probing(move || {
        Some(
            path.iter()
                .map(|p| ("PATH".to_owned(), p.clone()))
                .collect(),
        )
    })
}

fn real(cfg: &OrchConfig, login: Arc<LoginEnv>, clock: ccm_core::hosts::Clock) -> RealConfig {
    let roots = EnvRoots {
        claude_root: cfg.claude_root.clone(),
        claude_config_dir: cfg.claude_config_dir.clone(),
        agy_root: cfg.agy_root.clone(),
        agy_home: cfg.agy_home.clone(),
        codex_root: cfg.codex_root.clone(),
        opencode: cfg.opencode.clone(),
    };
    let config_dir = ConfigDir::new(&cfg.config_dir);
    RealConfig::headless(roots, config_dir, cfg.home.clone(), login, clock)
}
