use super::{
    handoff,
    plist::{self, Bundle},
    space,
};
use ccm_ui::{BuildIdentity, NoopUpdateHost, UpdateHost, UpdateState};
use serde_json::Value;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, PoisonError, mpsc},
    thread,
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_secs(2);
const CHECKING: &str = "Checking the session daemon…";

pub struct MacUpdateHost {
    root: PathBuf,
    config: PathBuf,
    running: Bundle,
    cache: Mutex<Cache>,
}

#[derive(Default)]
struct Cache {
    last: Option<Instant>,
    disk: Option<Bundle>,
    probe: Option<Probe>,
    receipt: Option<String>,
    spawn_error: Option<String>,
    restarting: bool,
}

enum Probe {
    Checking(mpsc::Receiver<Result<(), String>>),
    Compatible,
    Blocked(String, Instant),
}

impl Probe {
    fn start(helper: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        match thread::Builder::new().name("update-compatibility".into()).spawn(move || {
            let _ = tx.send(compatible(&helper));
        }) {
            Ok(_) => Self::Checking(rx),
            Err(err) => Self::Blocked(err.to_string(), Instant::now()),
        }
    }

    fn reason(&mut self) -> Option<String> {
        if let Self::Checking(rx) = self {
            *self = match rx.try_recv() {
                Ok(Ok(())) => Self::Compatible,
                Ok(Err(reason)) => Self::Blocked(reason, Instant::now()),
                Err(mpsc::TryRecvError::Empty) => return Some(CHECKING.into()),
                Err(mpsc::TryRecvError::Disconnected) => Self::Blocked("The daemon check stopped.".into(), Instant::now()),
            };
        }
        match self {
            Self::Blocked(reason, _) => Some(reason.clone()),
            _ => None,
        }
    }
}

fn compatible(helper: &Path) -> Result<(), String> {
    let mut child = Command::new(helper)
        .args(["_attach", "--probe"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Cannot check the updated ccm helper: {e}"))?;
    if let Err(err) = handoff::wait_exit(child.id() as i32, Duration::from_secs(15)) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("Could not check the session daemon: {err}"));
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() && out.stdout.starts_with(b"/") {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&out.stderr);
    let reason = message.trim();
    Err(if reason.is_empty() {
        "The updated ccm helper cannot attach. Let active turns finish before restarting.".into()
    } else {
        reason.to_owned()
    })
}

fn receipt(config: &Path, id: &BuildIdentity) -> Option<String> {
    let data = fs::read(config.join(handoff::FAILURE)).ok()?;
    let json: Value = serde_json::from_slice(&data).ok()?;
    if let Some(target) = json.get("target")
        && (target["build"] != id.build || target["commit"] != id.commit)
    {
        return None;
    }
    Some(json["reason"].as_str()?.to_owned())
}

impl MacUpdateHost {
    pub fn detect(config: impl Into<PathBuf>) -> Option<Self> {
        let override_path = env::var_os("CCM_WATCH_BUNDLE").map(PathBuf::from);
        if override_path.is_none() && rune::is_headless() {
            return None;
        }
        let root = plist::root(&env::current_exe().ok()?, override_path)?;
        Self::at(root, config.into()).ok()
    }

    pub fn host(config: impl Into<PathBuf>) -> Arc<dyn UpdateHost> {
        match Self::detect(config) {
            Some(host) => Arc::new(host),
            None => Arc::new(NoopUpdateHost),
        }
    }

    fn at(root: PathBuf, config: PathBuf) -> io::Result<Self> {
        let running = plist::read(&root)?;
        Ok(Self { root, config, running, cache: Mutex::default() })
    }

    fn state(&self, cache: &mut Cache, force: bool) -> UpdateState {
        if cache.restarting {
            return UpdateState::Restarting;
        }
        if force || cache.last.is_none_or(|t| t.elapsed() >= POLL) {
            cache.last = Some(Instant::now());
            let disk = plist::read(&self.root).ok();
            if cache.disk != disk {
                cache.probe = None;
                cache.receipt = None;
                cache.spawn_error = None;
                cache.disk = disk;
            }
            if let Some(target) = &cache.disk {
                cache.receipt = receipt(&self.config, &target.identity);
                if (target != &self.running || cache.receipt.is_some() || cache.spawn_error.is_some())
                    && (cache.probe.is_none() || matches!(&cache.probe, Some(Probe::Blocked(_, at)) if at.elapsed() >= POLL))
                {
                    cache.probe = Some(Probe::start(target.executable.with_file_name("ccm")));
                }
            }
        }
        let Some(disk) = &cache.disk else { return UpdateState::Current };
        let blocked_reason = cache.probe.as_mut().and_then(Probe::reason);
        if let Some(reason) = cache.spawn_error.as_ref().or(cache.receipt.as_ref()) {
            UpdateState::Failed { target: disk.identity.clone(), reason: reason.clone() }
        } else if disk == &self.running {
            UpdateState::Current
        } else {
            UpdateState::Ready { target: disk.identity.clone(), blocked_reason }
        }
    }

    fn restart(&self, exe: &Path, args: &[String]) -> io::Result<()> {
        let mut flags = vec![
            "--apply-update".into(),
            "--wait".into(),
            std::process::id().to_string(),
            "--dest".into(),
            self.root.to_string_lossy().into_owned(),
            "--config-dir".into(),
            self.config.to_string_lossy().into_owned(),
            "--relaunch".into(),
        ];
        if !args.is_empty() {
            flags.push("--".into());
            flags.extend_from_slice(args);
        }
        handoff::detached(exe, &flags, None)?;
        Ok(())
    }
}

impl UpdateHost for MacUpdateHost {
    fn running(&self) -> Option<BuildIdentity> {
        Some(self.running.identity.clone())
    }

    fn poll(&self) -> UpdateState {
        self.state(&mut self.cache.lock().unwrap_or_else(PoisonError::into_inner), false)
    }

    fn force_poll(&self) -> UpdateState {
        self.state(&mut self.cache.lock().unwrap_or_else(PoisonError::into_inner), true)
    }

    fn dismiss_failure(&self) {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        cache.receipt = None;
        cache.spawn_error = None;
        let _ = fs::remove_file(self.config.join(handoff::FAILURE));
    }

    fn begin_restart(&self, args: &[String]) -> Result<(), String> {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        match self.state(&mut cache, true) {
            UpdateState::Current => return Err("No update is available.".into()),
            UpdateState::Restarting => return Err("Restart is already in progress.".into()),
            UpdateState::Ready { .. } | UpdateState::Failed { .. } => {}
        }
        if let Some(reason) = cache.probe.as_mut().and_then(Probe::reason) {
            return Err(reason);
        }
        let disk = cache.disk.as_ref().ok_or("Missing update bundle")?;
        if let Err(err) = self.restart(&disk.executable, args) {
            let reason = format!("Cannot start the update: {err}");
            cache.spawn_error = Some(reason.clone());
            return Err(reason);
        }
        cache.restarting = true;
        Ok(())
    }

    fn window_space(&self, window_number: u32) -> Option<u64> {
        space::window_space(window_number)
    }

    fn move_window_to_space(&self, window_number: u32, target_space: u64, on_done: Box<dyn FnOnce() + Send>) {
        space::move_window_to_space(window_number, target_space, on_done);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::tests::{bundle, executable, until};

    #[test]
    fn throttles_checks_retries_blocked_probe_and_caches_success_per_executable() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("Fixture.app");
        bundle(&root, "1", "#!/bin/sh\n")?;
        let host = MacUpdateHost::at(root.clone(), tmp.path().to_owned())?;
        assert_eq!(host.poll(), UpdateState::Current);
        let exe = bundle(&root, "2", "#!/bin/sh\n")?;
        let helper = exe.with_file_name("ccm");
        executable(&helper, "#!/bin/sh\necho 'busy daemon' >&2\nexit 1\n")?;
        assert_eq!(host.poll(), UpdateState::Current);
        assert!(matches!(host.force_poll(), UpdateState::Ready { blocked_reason: Some(_), .. }));
        until(|| matches!(host.poll(), UpdateState::Ready { blocked_reason: Some(reason), .. } if reason == "busy daemon"));
        assert!(host.begin_restart(&[]).is_err());
        executable(&helper, "#!/bin/sh\n[ \"$*\" = '_attach --probe' ] || exit 1\necho /ready\n")?;
        {
            let mut cache = host.cache.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(Probe::Blocked(_, at)) = &mut cache.probe else { panic!("expected blocked probe") };
            *at -= POLL;
        }
        host.force_poll();
        until(|| matches!(host.poll(), UpdateState::Ready { target, blocked_reason: None } if target.build == "2"));
        fs::remove_file(&helper)?;
        assert!(matches!(host.force_poll(), UpdateState::Ready { blocked_reason: None, .. }));
        executable(&exe.with_extension("new"), "#!/bin/sh\n")?;
        fs::rename(exe.with_extension("new"), &exe)?;
        assert!(matches!(host.force_poll(), UpdateState::Ready { blocked_reason: Some(_), .. }));
        until(|| matches!(host.poll(), UpdateState::Ready { blocked_reason: Some(s), .. } if s.contains("Cannot check")));
        assert_eq!(host.running().map(|id| id.build), Some("1".into()));
        Ok(())
    }

    #[test]
    fn a_failed_spawn_keeps_the_app_running_and_can_be_dismissed() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("Fixture.app");
        bundle(&root, "1", "#!/bin/sh\n")?;
        let host = MacUpdateHost::at(root.clone(), tmp.path().to_owned())?;
        bundle(&root, "2", "invalid executable")?;
        host.force_poll();
        until(|| matches!(host.poll(), UpdateState::Ready { blocked_reason: None, .. }));
        assert!(host.begin_restart(&[]).is_err());
        assert!(matches!(host.force_poll(), UpdateState::Failed { .. }));
        host.dismiss_failure();
        assert!(matches!(host.poll(), UpdateState::Ready { blocked_reason: None, .. }));
        Ok(())
    }

    const RECORD_ARGS: &str = r#"#!/bin/sh
printf '%s\n' "$$" "$@" >"$0.tmp" && /bin/mv "$0.tmp" "$0.args"
"#;

    fn restart_args(exe: &Path) -> io::Result<String> {
        let path = exe.with_extension("args");
        until(|| path.exists());
        let text = fs::read_to_string(path)?;
        let (pid, args) = text.split_once('\n').ok_or_else(|| io::Error::other("missing pid"))?;
        let pid = pid.parse::<i32>().map_err(io::Error::other)?;
        assert_eq!(unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) }, pid);
        Ok(args.to_owned())
    }

    #[test]
    fn retry_with_a_receipt_for_the_running_build_waits_for_a_compatible_probe() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("Test.app");
        let exe = bundle(&root, "1", RECORD_ARGS)?;
        let host = MacUpdateHost::at(root, tmp.path().to_owned())?;
        let receipt = tmp.path().join(handoff::FAILURE);
        fs::write(&receipt, r#"{"target":{"build":"1","commit":"abc&def"},"reason":"launch failed"}"#)?;
        assert!(matches!(host.poll(), UpdateState::Failed { reason, .. } if reason == "launch failed"));
        until(|| host.begin_restart(&[]).is_ok());
        assert_eq!(host.poll(), UpdateState::Restarting);
        assert!(restart_args(&exe)?.starts_with("--apply-update\n"));
        assert!(receipt.exists(), "only the handoff helper clears the receipt on retry");
        Ok(())
    }

    #[test]
    fn same_build_replacement_restarts_once_and_passes_clean_arguments() -> io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("Test Bundle.app");
        let exe = bundle(&root, "1", "#!/bin/sh\n")?;
        let host = MacUpdateHost::at(root.clone(), tmp.path().to_owned())?;
        assert!(host.begin_restart(&[]).is_err());
        executable(&exe.with_extension("new"), RECORD_ARGS)?;
        fs::rename(exe.with_extension("new"), &exe)?;
        host.force_poll();
        until(|| matches!(host.poll(), UpdateState::Ready { blocked_reason: None, .. }));
        host.begin_restart(&["--relaunch-windows".into(), r#"[{"kind":"session","state":{"filters":{"text":"one two"}}}]"#.into()])
            .map_err(io::Error::other)?;
        assert_eq!(host.poll(), UpdateState::Restarting);
        assert!(host.begin_restart(&[]).is_err());
        let args = restart_args(&exe)?;
        assert_eq!(
            args,
            format!(
                "--apply-update\n--wait\n{}\n--dest\n{}\n--config-dir\n{}\n--relaunch\n--\n--relaunch-windows\n{}\n",
                std::process::id(),
                root.display(),
                tmp.path().display(),
                r#"[{"kind":"session","state":{"filters":{"text":"one two"}}}]"#
            )
        );
        Ok(())
    }
}
