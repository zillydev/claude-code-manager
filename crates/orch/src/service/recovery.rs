//! A persistent daemon arms recovery before committing to a clean exit. The caller normally wins.
use crate::{OrchConfig, client};
use std::process::{Command, Stdio};
use std::time::Duration;

pub(crate) fn arm(cfg: &OrchConfig) -> Result<(), String> {
    if !cfg.timers.persist || cfg.custom_roots || !super::installed(cfg)? {
        return Ok(());
    }
    // On Linux current_exe can point at an unlinked image during an upgrade.
    let exe = super::configured_executable(cfg)
        .or_else(|| std::env::current_exe().ok())
        .ok_or("cannot locate ccm for reload recovery")?;
    let mut helper = Command::new(exe);
    helper
        .args(["_daemon", "--recover-reload"])
        .arg(std::process::id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    client::detach(&mut helper);
    helper
        .spawn()
        .map_err(|e| format!("starting reload recovery: {e}"))?;
    Ok(())
}

pub fn recover(cfg: &OrchConfig, outgoing: i32) -> Result<(), String> {
    if cfg.custom_roots {
        return Err("reload recovery requires the installed service".into());
    }
    if !ccm_core::timing::poll_until(
        crate::client::RETIRE,
        || !matches!(crate::lock::daemon_identity(cfg), Some((pid, _)) if pid == outgoing),
    ) {
        return Err("outgoing daemon still owns the runtime".into());
    }
    for seconds in [1, 3, 6] {
        if ccm_core::timing::poll_every(
            Duration::from_secs(seconds),
            Duration::from_millis(100),
            || client::running(cfg).unwrap_or(false),
        ) || !super::installed(cfg)?
        {
            break;
        }
        // One start per attempt. Never bootstrap, stop, or replace a running job.
        if cfg!(target_os = "macos") {
            super::macos::launchctl(&["kickstart", &super::macos::target()]).ok();
        } else if cfg!(target_os = "linux") {
            super::systemctl(cfg, &["start", super::SERVICE]).ok();
        }
    }
    Ok(())
}
