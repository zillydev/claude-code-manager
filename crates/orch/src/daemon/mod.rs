//! The daemon (`ccm _daemon`): one per runtime dir, on a Unix socket only its user can reach. It hosts sessions through
//! ccm-core's `Hosts` with the CLIs and settings the app uses, runs every verb through the pure `machine`, keeps a
//! journal so a stopped daemon's sessions still list, and exits on its own a minute after its last host.

mod conn;
pub mod disk;
pub mod host;
mod run;

use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;

use ccm_core::driver::DriverFactory;
use ccm_core::hosts::HostStores;
use ccm_core::persist::{ConfigDir, ConfigStore, InfoStore, PendingStore, ReturnedStore};
use ccm_core::real::{EnvRoots, LoginEnv, RealConfig, host_kit, wall_clock};

use crate::clock::Clock;
use crate::config::OrchConfig;
use crate::journal::Journal;
use crate::machine::{Input, Machine};

pub use conn::Msg;

/// A running daemon: its loop's thread, joined once it exits.
pub struct Handle {
    thread: JoinHandle<()>,
    pub socket: PathBuf,
}

impl Handle {
    /// Blocks until the daemon has exited.
    pub fn join(self) {
        self.thread.join().ok();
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
    cfg.check_socket()?;
    std::fs::create_dir_all(&cfg.runtime_dir)
        .map_err(|e| format!("could not make {}: {e}", cfg.runtime_dir.display()))?;
    std::fs::set_permissions(&cfg.runtime_dir, std::fs::Permissions::from_mode(0o700)).ok();
    let held = crate::lock::daemon(&cfg).map_err(|e| {
        format!(
            "another daemon already serves {}: {e}",
            cfg.runtime_dir.display()
        )
    })?;
    let socket = cfg.socket();
    // The lock is ours, so a socket file left here is a dead daemon's.
    std::fs::remove_file(&socket).ok();
    let listener = UnixListener::bind(&socket)
        .map_err(|e| format!("could not listen on {}: {e}", socket.display()))?;

    let (tx, rx) = channel::<Msg>();
    let wake = tx.clone();
    let kit = kit(&cfg);
    let host = host::Host::new(
        factory.unwrap_or(kit.factory),
        kit.launch,
        stores(&cfg),
        Arc::new(move || drop(wake.send(Msg::Wake))),
    );
    let ticks = tx.clone();
    clock.on_advance(Box::new(move || drop(ticks.send(Msg::Wake))));
    let journal = Journal::new(&cfg.state_dir);
    let mut machine = Machine::new(cfg.timers, cfg.build_id.clone(), clock.now());
    let recovered = machine.step(clock.now(), Input::Recovered(journal.load()));

    let stop = Arc::new(AtomicBool::new(false));
    let accepting = accept_thread(listener, tx, Arc::clone(&stop))?;
    let mut daemon = run::Daemon::new(cfg, clock, machine, host, journal, held, stop, accepting);
    daemon.execute(recovered);
    let thread = std::thread::Builder::new()
        .name("ccm-orch-daemon".into())
        .spawn(move || daemon.run(&rx))
        .map_err(|e| format!("could not start the daemon's loop: {e}"))?;
    Ok(Handle { thread, socket })
}

/// The production daemon: the real CLIs on the system clock. `ready` hears whether the socket is up before the loop
/// runs, so the client that started it can connect at once.
pub fn serve(cfg: OrchConfig, ready: impl FnOnce(Result<(), &str>)) -> Result<(), String> {
    match start(cfg, Arc::new(crate::clock::SystemClock::new()), None) {
        Ok(handle) => {
            ready(Ok(()));
            handle.join();
            Ok(())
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

fn accept_thread(
    listener: UnixListener,
    tx: Sender<Msg>,
    stop: Arc<AtomicBool>,
) -> Result<JoinHandle<()>, String> {
    std::thread::Builder::new()
        .name("ccm-orch-accept".into())
        .spawn(move || conn::accept(listener, tx, stop))
        .map_err(|e| format!("could not start the daemon's accept thread: {e}"))
}

/// The app's own factory and launch (its CLI lookup, settings and session locks), over `cfg`'s roots.
fn kit(cfg: &OrchConfig) -> ccm_core::real::HostKit {
    let roots = EnvRoots {
        claude_root: cfg.claude_root.clone(),
        claude_config_dir: cfg.claude_config_dir.clone(),
        agy_root: cfg.agy_root.clone(),
        agy_home: cfg.agy_home.clone(),
        codex_root: cfg.codex_root.clone(),
    };
    let config_dir = ConfigDir::new(&cfg.config_dir);
    let settings = ConfigStore::new(config_dir.config_json()).peek();
    let login = Arc::new(LoginEnv::with_path(cfg.path.clone()));
    let real = RealConfig::headless(roots, config_dir, cfg.home.clone(), login, wall_clock());
    host_kit(&real, &settings, crate::lock::OWNER)
}

/// The daemon's own prompt stores and provider cache, apart from the app's.
fn stores(cfg: &OrchConfig) -> HostStores {
    HostStores {
        returned: Arc::new(ReturnedStore::new(cfg.state_dir.join("returned.json"))),
        pending: Arc::new(PendingStore::new(cfg.state_dir.join("pending.json"))),
        infos: Arc::new(InfoStore::new(cfg.state_dir.join("chat-info.json"))),
        branch_of: Arc::new(ccm_core::store::branch_of),
        clock: wall_clock(),
    }
}
