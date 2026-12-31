use crate::{NEVER, script};
use ccm_core::{
    run::{Files, Marker, RunRequest, RunResponse},
    timing::poll_until,
};
use claude_code_manager_core::{
    automations::{
        config::Snapshot,
        plan::{Outcome, Phase, Record},
        store::Store,
    },
    registry::{RegistryStore, testkit},
};
use claude_code_manager_orch::{
    OrchConfig, client,
    clock::{Clock, SystemClock, VirtualClock},
    daemon,
    protocol::{Attempt, Request, Response},
    scheduler::{self, Action},
};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use uuid::Uuid;

struct Site {
    handle: Option<daemon::Handle>,
    cfg: OrchConfig,
    db: Store,
    id: Uuid,
    cwd: PathBuf,
    full: Arc<AtomicBool>,
    clock: Arc<dyn Clock>,
    _dir: tempfile::TempDir,
}
pub fn exe() -> PathBuf {
    let path = std::env::var_os("CCM_SHIM_TEST_EXE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/ccm")
        });
    assert!(path.is_file(), "build the real ccm helper with make test");
    path.canonicalize().unwrap()
}

impl Site {
    fn new(body: &str, policy: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut cfg = OrchConfig::in_dir(root);
        cfg.custom_roots = true;
        cfg.shim_exe = Some(exe());
        cfg.path = Some(format!("{}:/usr/bin:/bin", root.join("bin").display()));
        for d in ["home", "claude", "codex", "bin"] {
            fs::create_dir(root.join(d)).unwrap();
        }
        std::os::unix::fs::symlink(exe(), root.join("bin/ccm")).unwrap();
        let reg = RegistryStore::new(&cfg.config_dir);
        testkit::space(&reg, "dev", &root.join("space")).unwrap();
        let (id, w) = reg.init_automation("dev", "scheduled", None).unwrap();
        let db = reg.automations();
        fs::write(w.path.join("run.sh"), body).unwrap();
        let text = format!("command=['/bin/sh','run.sh']\n{policy}");
        fs::write(w.path.join("automation.toml"), &text).unwrap();
        db.apply(
            id,
            Snapshot::parse(&text, chrono::DateTime::UNIX_EPOCH).unwrap(),
            0,
        )
        .unwrap();
        Self {
            cfg,
            db,
            id,
            cwd: w.path,
            full: Arc::new(AtomicBool::new(true)),
            clock: Arc::new(SystemClock::new()),
            handle: None,
            _dir: dir,
        }
    }
    fn env(&self) -> Vec<(String, String)> {
        let cfg = &self.cfg;
        let mut env = vec![("PATH".into(), cfg.path.clone().unwrap())];
        let opencode = self._dir.path().join("opencode");
        for (key, path) in [
            ("CCM_OPENCODE_HOME", &opencode),
            ("HOME", cfg.home.as_ref().unwrap()),
            ("CCM_ORCH_RUNTIME_DIR", &cfg.runtime_dir),
            ("CCM_ORCH_STATE_DIR", &cfg.state_dir),
            ("CLAUDE_CODE_MANAGER_CONFIG_DIR", &cfg.config_dir),
            ("CLAUDE_CONFIG_DIR", &cfg.claude_root),
            ("CODEX_HOME", &cfg.codex_root),
        ] {
            env.push((key.into(), path.display().to_string()));
        }
        env
    }
    fn start(&mut self, factory: Option<Arc<dyn ccm_core::driver::DriverFactory>>) {
        let full = self.full.clone();
        let sandbox = scheduler::Sandbox {
            full_wake: Arc::new(move || full.load(Ordering::SeqCst)),
            controlled: true,
            env: self.env(),
        };
        self.handle = Some(
            daemon::start_isolated(self.cfg.clone(), self.clock.clone(), factory, sandbox).unwrap(),
        );
    }
    fn one(&self, request: Request) -> Response {
        client::request(&self.cfg, &request, None)
            .unwrap()
            .deadline(NEVER)
            .next()
            .unwrap()
            .unwrap()
    }
    fn cli(&self, args: &[&str]) -> serde_json::Value {
        let out = Command::new(exe())
            .env_clear()
            .envs(self.env())
            .current_dir(&self.cwd)
            .arg("automation")
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn run(&self) -> Uuid {
        self.cli(&["run", "--slot", "east"])["run_id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap()
    }
    fn state(&self) -> Record {
        self.db
            .load()
            .unwrap()
            .automations
            .remove(&self.id)
            .unwrap()
    }
    fn until(&self, test: impl Fn(&Record) -> bool) {
        assert!(
            poll_until(NEVER, || test(&self.state())),
            "{:?}",
            self.state()
        );
    }
    fn files(&self, run: Uuid, n: u32) -> Files {
        Files::new(&self.cfg.config_dir, &self.cfg.runtime_dir, self.id, run, n)
    }
    fn attempt(&self, run: Uuid, n: u32) -> Attempt {
        Attempt {
            automation_id: self.id.to_string(),
            run_id: run.to_string(),
            attempt: n,
        }
    }
    fn running(&self, run: Uuid, n: u32) -> Files {
        let files = self.files(run, n);
        assert!(
            poll_until(NEVER, || files.attach(&self.attempt(run, n)).is_ok()),
            "{:?}",
            self.state()
        );
        files
    }
    /// Holds the lock a replacing client holds, or a `ccm` the script starts between the daemons starts one of its own.
    fn reload(&mut self) {
        let mut runtime = claude_code_manager_orch::lock::sessions(&self.cfg);
        runtime.dir.clone_from(&self.cfg.runtime_dir);
        let mut swap = None;
        // A client looking whether a swap is on holds the lock for that moment.
        assert!(poll_until(NEVER, || {
            swap = runtime.acquire("reload").ok();
            swap.is_some()
        }));
        assert_eq!(self.one(Request::Reload), Response::Reloading);
        self.handle.take().unwrap().join().unwrap();
        self.start(None);
    }
}
impl Drop for Site {
    fn drop(&mut self) {
        if let Some(a) = self.state().active {
            let f = self.files(a.run_id, a.attempt);
            let _ = f.command(&self.attempt(a.run_id, a.attempt), RunRequest::Cancel);
            if let Ok(Some(marker)) = Files::read::<Marker>(&f.marker)
                && !poll_until(std::time::Duration::from_secs(4), || !marker.group_alive())
            {
                marker.supervisor.kill();
                marker.kill_group();
            }
        }
        if let Some(handle) = self.handle.take() {
            handle.shutdown().unwrap();
        }
    }
}

/// Lets the scheduler's delays pass with the wall clock left where it was: a poll loop on a loaded machine turns often
/// enough to carry it into the next slot otherwise.
fn tick(clock: &VirtualClock) {
    clock.advance(300);
    clock.rewind_wall(300);
}

#[test]
fn real_supervisor_survives_reload_caps_output_and_records_reports() {
    let mut site = Site::new(
        r#"set -eu
echo "$CCM_AUTOMATION_ID $CCM_AUTOMATION_RUN_ID $CCM_AUTOMATION_ATTEMPT $CCM_AUTOMATION_SLOT"
echo before >&2
ccm automation report --summary review --attention --key item
while [ ! -f release ]; do /bin/sleep 0.05; done
/usr/bin/head -c 12000000 /dev/zero
echo ended > drained
"#,
        "",
    );
    let root = site._dir.path();
    site.cfg.runtime_dir =
        root.join("r".repeat(82usize.saturating_sub(root.as_os_str().len()).max(1)));
    site.start(None);
    assert_eq!(site.cli(&["doctor"])["owner"], true);
    let run = site.run();
    site.until(|r| r.active.as_ref().is_some_and(|a| !a.reports.is_empty()));
    let f = site.running(run, 1);
    let marker = Files::read::<Marker>(&f.marker).unwrap().unwrap();
    assert!(f.socket.as_os_str().len() > 104);
    site.reload();
    assert!(marker.supervisor.alive());
    fs::write(site.cwd.join("release"), "").unwrap();
    site.until(|r| r.active.is_none());
    assert!(site.cwd.join("drained").exists());
    assert_eq!(site.state().unresolved.len(), 1);
    let log = fs::read(&f.log).unwrap();
    assert!(log.len() <= 10 * 1024 * 1024 && log.ends_with(b"[log truncated at 10 MiB]\n"));
    assert!(String::from_utf8_lossy(&log[..300]).contains(&format!("{} {run} 1 east", site.id)));
    assert_eq!(
        site.cli(&["runs", "--limit", "1"])[0]["outcome"],
        "attention"
    );
}

#[test]
fn timeout_is_awake_time_and_stale_attempts_are_fenced() {
    let mut site = Site::new(
        "exec /bin/sleep 120",
        "[policy]\ntimeout='2s'\nretries=1\nretry_delay='1ms'",
    );
    site.start(None);
    let run = site.run();
    let ctx = site.attempt(run, 1);
    let f = site.running(run, 1);
    assert!(matches!(
        f.command(&ctx, RunRequest::Advance(2001)).unwrap(),
        RunResponse::Hello {
            awake_remaining_ms: 0,
            ..
        }
    ));
    site.running(run, 2);
    let report = claude_code_manager_core::automations::plan::Report {
        summary: "stale".into(),
        key: None,
        outcome: Outcome::Quiet,
        extra: Default::default(),
    };
    assert!(matches!(
        site.one(Request::Automation(Action::Report {
            attempt: ctx.clone(),
            report
        })),
        Response::Error { .. }
    ));
    assert!(matches!(
        site.one(Request::Spawn {
            automation: Some(ctx),
            provider: ccm_domain::Provider::Claude,
            cwd: site.cwd.display().to_string(),
            prompt: "stale".into(),
            model: None,
            effort: None,
            parent: None
        }),
        Response::Error { .. }
    ));
    site.cli(&["cancel", &run.to_string()]);
    site.until(|r| r.active.is_none());
    let rows = site.db.history(site.id).entries().unwrap();
    assert!(
        rows.iter()
            .any(|e| e.outcome == Some(Outcome::Failed) && e.extra["reason"] == "timeout")
    );
    assert_eq!(rows.last().unwrap().outcome, Some(Outcome::Canceled));
}

#[test]
fn dark_wake_waits_and_clock_rewind_does_not_reclaim() {
    let mut site = Site::new(
        "date -u >> starts",
        "[[schedule]]\ncron='* * * * *'\ntimezone='UTC'",
    );
    let clock = Arc::new(VirtualClock::new());
    site.clock = clock.clone();
    site.full.store(false, Ordering::SeqCst);
    site.start(None);
    site.cli(&["enable"]);
    clock.advance_wall(60000);
    site.until(|r| r.active.as_ref().is_some_and(|a| a.phase == Phase::Pending));
    assert!(!site.cwd.join("starts").exists());
    site.full.store(true, Ordering::SeqCst);
    clock.advance_wall(3000);
    assert!(poll_until(NEVER, || {
        tick(&clock);
        site.cwd.join("starts").exists() && site.state().active.is_none()
    }));
    clock.rewind_wall(10000);
    clock.advance_wall(10000);
    site.cli(&["pause"]);
    assert_eq!(
        fs::read_to_string(site.cwd.join("starts"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}
mod crash;
mod desktop;
mod policy;
mod questions;
mod wire;
