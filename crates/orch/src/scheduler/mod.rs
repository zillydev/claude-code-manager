//! The daemon loop supplies host facts and deadlines. One worker owns claims, supervision and settlement.
mod actions;
mod desktop;
mod reconcile;
mod settle;
mod view;
use crate::{
    OrchConfig,
    clock::Clock,
    machine::Machine,
    protocol::{Attempt, Response},
    service,
};
pub use actions::pause;
use anyhow::{Context, Result, ensure};
use ccm_core::{
    hosts::Hosts,
    power,
    real::LoginEnv,
    run::{Files, Launch},
};
pub use claude_code_manager_core::automations::view::{logs, runs};
use claude_code_manager_core::automations::{
    plan::{Active, Phase, Record, Report},
    store::Store,
};
use claude_code_manager_core::store::opencode::Home;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use uuid::Uuid;
pub use view::offline_doctor;

const INSTALL: &str = "Run ccm daemon install to start the automation scheduler";
type Questions = BTreeMap<Attempt, BTreeSet<String>>;
type Reply = Box<dyn FnOnce(Response) + Send>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    Enable { id: Uuid },
    Pause { id: Uuid },
    Run { id: Uuid, slot: Option<String> },
    Cancel { run_id: Uuid },
    Report { attempt: Attempt, report: Report },
    Doctor,
}

enum Job {
    Tick,
    HistoryChanged,
    Questions(Questions),
    Act(Action, Reply),
    Stop,
}

pub struct Scheduler {
    tx: Option<mpsc::Sender<Job>>,
    worker: Option<std::thread::JoinHandle<()>>,
    due: Arc<AtomicU64>,
    previous: (u64, u64),
    questions: Questions,
    db: Store,
    starts: Arc<std::sync::Mutex<BTreeSet<Attempt>>>,
    activated: bool,
    reason: String,
    _listener: Option<power::Listener>,
}

pub(crate) struct Options {
    pub login: Arc<LoginEnv>,
    pub wake: ccm_core::Waker,
    pub sandbox: Option<Sandbox>,
}

/// Supplied by the offline and live harnesses only, never decoded from a client or daemon command line.
#[derive(Clone)]
pub struct Sandbox {
    pub full_wake: Arc<dyn Fn() -> bool + Send + Sync>,
    pub controlled: bool,
    pub env: Vec<(String, String)>,
}

struct Worker {
    cfg: OrchConfig,
    db: Store,
    clock: Arc<dyn Clock>,
    hosts: Hosts,
    exe: PathBuf,
    env: Vec<(String, String)>,
    sandbox: Option<Sandbox>,
    questions: Questions,
    launching: BTreeMap<Attempt, Instant>,
    canceling: BTreeMap<Attempt, Instant>,
    groups: BTreeMap<Attempt, Vec<ccm_core::run::Identity>>,
    peers: BTreeMap<Attempt, reconcile::Peer>,
    starts: Arc<std::sync::Mutex<BTreeSet<Attempt>>>,
    _lock: File,
}

pub fn live(cfg: &OrchConfig) -> bool {
    Store::new(&cfg.config_dir).load().map_or(true, |data| {
        data.automations.values().any(|r| r.active.is_some())
    })
}

fn authorize(cfg: &OrchConfig, sandbox: bool) -> Result<File> {
    if !sandbox {
        ensure!(
            cfg.timers.persist
                && !cfg.custom_roots
                && service::installed(cfg).map_err(anyhow::Error::msg)?,
            "not running under the installed service with default roots"
        );
        let pid = std::process::id();
        if cfg!(target_os = "macos") {
            let job = service::macos::loaded_job()
                .map_err(anyhow::Error::msg)?
                .context("LaunchAgent is not loaded")?;
            ensure!(job.pid == Some(pid), "launchd reports a different owner");
            let path = job
                .path
                .or_else(|| service::macos::plist_path(cfg))
                .context("missing LaunchAgent path")?;
            ensure!(
                service::macos::plist_abandons_process_group(&std::fs::read_to_string(path)?),
                "LaunchAgent must set AbandonProcessGroup"
            );
        } else if cfg!(target_os = "linux") {
            let property = |key| service::linux::property(cfg, key).map_err(anyhow::Error::msg);
            ensure!(
                property("MainPID")?.parse::<u32>()? == pid,
                "systemd reports a different owner"
            );
            ensure!(
                property("KillMode")? == "process",
                "systemd must set KillMode=process"
            );
        } else {
            anyhow::bail!("unsupported service manager");
        }
    }
    let dir = cfg.config_dir.join("automations");
    std::fs::create_dir_all(&dir)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("scheduler.lock"))?;
    lock.try_lock()
        .context("another scheduler owns scheduler.lock")?;
    Ok(lock)
}

impl Scheduler {
    pub(crate) fn start(
        cfg: &OrchConfig,
        clock: Arc<dyn Clock>,
        hosts: Hosts,
        opts: Options,
    ) -> Self {
        let db = Store::new(&cfg.config_dir);
        let mut scheduler = Self {
            db: db.clone(),
            starts: Default::default(),
            activated: false,
            tx: None,
            worker: None,
            due: Arc::new(AtomicU64::new(u64::MAX)),
            previous: (clock.now(), clock.epoch_ms()),
            questions: Questions::new(),
            reason: String::new(),
            _listener: None,
        };
        let lock = match authorize(cfg, opts.sandbox.is_some()) {
            Ok(l) => l,
            Err(e) => {
                scheduler.reason = format!("{e:#}");
                return scheduler;
            }
        };
        let Some(exe) = cfg
            .shim_exe
            .clone()
            .or_else(|| std::env::current_exe().ok())
        else {
            scheduler.reason = "missing ccm executable".into();
            return scheduler;
        };
        let env = environment(&opts, cfg.opencode.as_ref());
        let (tx, rx) = mpsc::channel();
        let wake_tx = tx.clone();
        if opts.sandbox.is_none() {
            scheduler._listener = power::listen(Arc::new(move || {
                wake_tx.send(Job::Tick).ok();
            }));
        }
        let worker = Worker {
            db,
            clock,
            hosts,
            exe,
            env,
            cfg: cfg.clone(),
            sandbox: opts.sandbox,
            questions: Questions::new(),
            launching: BTreeMap::new(),
            canceling: BTreeMap::new(),
            peers: BTreeMap::new(),
            groups: BTreeMap::new(),
            starts: scheduler.starts.clone(),
            _lock: lock,
        };
        scheduler.due.store(0, Ordering::Release);
        let due = scheduler.due.clone();
        let events = tx.clone();
        match std::thread::Builder::new()
            .name("ccm-scheduler".into())
            .spawn(move || worker.pump(rx, events, due, opts.wake))
        {
            Ok(join) => {
                scheduler.worker = Some(join);
                scheduler.tx = Some(tx);
            }
            Err(e) => scheduler.reason = e.to_string(),
        }
        scheduler
    }

    pub fn owner(&self) -> bool {
        self.tx.is_some()
    }

    fn port(&self) -> Port {
        Port {
            tx: self.tx.clone(),
            db: self.db.clone(),
            reason: self.reason.clone(),
        }
    }

    pub(crate) fn action(&self, action: Action, reply: Reply) {
        self.port().action(action, reply);
    }

    pub(crate) fn observe(&mut self, machine: &Machine) {
        let Some(tx) = &self.tx else { return };
        let mut questions = Questions::new();
        for s in machine.sessions().filter(|s| !s.cards.is_empty()) {
            if let Some(ctx) = &s.automation {
                questions
                    .entry(ctx.clone())
                    .or_default()
                    .extend(s.cards.iter().map(|card| format!("{}:{}", s.id, card.id)));
            }
        }
        if questions != self.questions {
            self.questions = questions.clone();
            if self.activated {
                tx.send(Job::Questions(questions)).ok();
            }
        }
    }

    pub(crate) fn budget(
        &mut self,
        clock: &dyn Clock,
        machine: Option<Duration>,
    ) -> Option<Duration> {
        let Some(tx) = &self.tx else { return machine };
        if !self.activated {
            self.activated = true;
            tx.send(Job::Questions(self.questions.clone())).ok();
        }
        let now = clock.now();
        let wall = clock.epoch_ms();
        let elapsed = now.saturating_sub(self.previous.0);
        let jump =
            self.previous.1.saturating_add(elapsed).abs_diff(wall) > 1000 || wall < self.previous.1;
        self.previous = (now, wall);
        if jump || now >= self.due.load(Ordering::Acquire) {
            self.due.store(u64::MAX, Ordering::Release);
            tx.send(Job::Tick).ok();
        }
        let duration = Duration::from_millis(
            self.due
                .load(Ordering::Acquire)
                .saturating_sub(now)
                .min(1000),
        );
        Some(machine.map_or(duration, |m| m.min(duration)))
    }

    pub(crate) fn stop(&mut self) {
        if let Some(tx) = self.tx.take() {
            tx.send(Job::Stop).ok();
        }
        if let Some(worker) = self.worker.take() {
            worker.join().ok();
        }
    }
}
/// What takes an action for the scheduler, whether or not this daemon owns it.
struct Port {
    tx: Option<mpsc::Sender<Job>>,
    db: Store,
    reason: String,
}

impl Port {
    fn action(&self, action: Action, reply: Reply) {
        if let Some(tx) = &self.tx {
            if let Err(mpsc::SendError(Job::Act(_, reply))) = tx.send(Job::Act(action, reply)) {
                reply(Response::error("scheduler stopped"));
            }
        } else if matches!(action, Action::Doctor) {
            reply(view::doctor(
                false,
                &self.reason,
                power::full_wake(),
                &self.db,
            ));
        } else if let Action::Pause { id } = action {
            reply(actions::response(actions::pause(&self.db, id)));
        } else {
            reply(Response::error(INSTALL));
        }
    }
}

impl Drop for Scheduler {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What a command runs with: its `ccm` must reach this daemon, so the roots other shells may move are left out, and
/// OpenCode's, which this daemon took from the same shells, are held to `opencode`.
fn environment(opts: &Options, opencode: Option<&Home>) -> Vec<(String, String)> {
    if let Some(f) = &opts.sandbox {
        return f.env.clone();
    }
    let mut vars: BTreeMap<_, _> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect();
    vars.extend(
        opts.login
            .vars()
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "HOME" | "XDG_RUNTIME_DIR" | "TMPDIR"))
            .cloned(),
    );
    for key in ccm_core::real::scrubbed(vars.keys().cloned()) {
        vars.remove(&key);
    }
    for key in [
        "CLAUDE_CONFIG_DIR",
        "CCM_AGY_ROOT",
        "CCM_AGY_HOME",
        "CODEX_HOME",
        "CLAUDE_CODE_MANAGER_CONFIG_DIR",
        "CLAUDE_CODE_MANAGER_CACHE_DIR",
        "CCM_ORCH_RUNTIME_DIR",
        "CCM_ORCH_STATE_DIR",
        "OLDPWD",
        "PWD",
        "SHLVL",
        "_",
    ] {
        vars.remove(key);
    }
    if let Some(home) = opencode {
        let var = |key: &str| vars.get(key).map(Into::into);
        let missing = home.env(var, vars.get("HOME").map(Path::new));
        vars.extend(missing);
    }
    vars.into_iter().collect()
}

impl Worker {
    fn pump(
        mut self,
        rx: mpsc::Receiver<Job>,
        tx: mpsc::Sender<Job>,
        due: Arc<AtomicU64>,
        wake: ccm_core::Waker,
    ) {
        use notify::Watcher;
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if let Ok(e) = event
                    && !e.kind.is_access()
                    && e.paths.iter().any(|p| p.ends_with("automations.json"))
                {
                    tx.send(Job::Tick).ok();
                }
            })
            .ok();
        if let Some(w) = &mut watcher {
            w.watch(
                &self.cfg.config_dir.join("automations"),
                notify::RecursiveMode::NonRecursive,
            )
            .ok();
        }
        if let Err(e) = self.db.clean_orphans() {
            eprintln!("ccm: cleaning automation drafts: {e:#}");
        }
        let mut ready = false;
        if let Err(e) = self.recover_cleanup() {
            eprintln!("ccm: cleaning settled attempts: {e:#}");
        }
        while let Ok(job) = rx.recv() {
            match job {
                Job::Stop => break,
                Job::HistoryChanged => {
                    wake();
                    continue;
                }
                Job::Questions(q) => {
                    self.questions = q;
                    ready = true;
                }
                Job::Act(action, reply) => reply(self.action(action)),
                Job::Tick if !ready => continue,
                Job::Tick => {}
            }
            let wait = match self.reconcile() {
                Ok(ms) => ms,
                Err(e) => {
                    eprintln!("ccm: automation reconciliation: {e:#}");
                    1000
                }
            };
            due.store(self.clock.now().saturating_add(wait), Ordering::Release);
            wake();
        }
    }
    #[cfg(debug_assertions)]
    fn checkpoint(&self, stage: &str) {
        if self.sandbox.as_ref().is_some_and(|s| s.controlled) {
            ccm_core::run::checkpoint(&self.cfg.runtime_dir, stage);
        }
    }
    fn now(&self) -> i64 {
        self.clock.epoch_ms().min(i64::MAX as u64) as i64
    }
    fn full(&self) -> Option<bool> {
        self.sandbox
            .as_ref()
            .map_or_else(power::full_wake, |s| Some((s.full_wake)()))
    }
}
fn context(id: Uuid, run: &Active) -> Attempt {
    Attempt {
        automation_id: id.to_string(),
        run_id: run.run_id.to_string(),
        attempt: run.attempt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command's `ccm` and `opencode` find this daemon's sessions, whichever shell's exports it was given.
    #[test]
    fn a_command_uses_the_daemons_opencode_folders() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = OrchConfig::in_dir(dir.path());
        for login in [
            vec![],
            vec![("OPENCODE_DB".to_owned(), "/login.db".to_owned())],
        ] {
            let opts = Options {
                login: Arc::new(LoginEnv::fixed(login)),
                wake: Arc::new(|| {}),
                sandbox: None,
            };
            let env: BTreeMap<_, _> = environment(&opts, cfg.opencode.as_ref())
                .into_iter()
                .collect();
            let home = env.get("HOME").map(Path::new);
            let read = Home::from_vars(|key| env.get(key).map(Into::into), home).unwrap();
            assert_eq!(read, cfg.opencode);
        }
    }
}
