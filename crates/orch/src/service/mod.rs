//! User service integration: systemd user units on Linux and a launchd LaunchAgent on macOS.
//! Running the daemon under the OS service manager isolates it and its shims from desktop app coalitions.

pub mod linux;
pub mod macos;
pub mod recovery;

use std::path::PathBuf;
use std::time::Duration;

use crate::OrchConfig;

pub use linux::{SERVICE, SLICE, Units, render, systemctl, unit_dir};

#[derive(Debug, PartialEq, Eq)]
pub enum Owner {
    Service(u32),
    OnDemand(u32),
}

pub fn socket_pid(cfg: &OrchConfig) -> Result<Option<u32>, String> {
    let socket = match crate::client::duplex(cfg) {
        Ok(socket) => socket,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(format!("checking {}: {e}", cfg.socket().display())),
    };
    #[cfg(target_os = "linux")]
    let pid = ccm_core::transport::local::peer_pid(&socket).map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "linux"))]
    let pid = crate::journal::Journal::new(&cfg.state_dir)
        .read_index()
        .pid;
    drop(socket);
    Ok((pid != 0).then_some(pid))
}

pub fn installed(cfg: &OrchConfig) -> Result<bool, String> {
    if cfg!(target_os = "linux") {
        linux::installed(cfg)
    } else if cfg!(target_os = "macos") {
        macos::installed(cfg)
    } else {
        Ok(false)
    }
}

pub fn active(cfg: &OrchConfig) -> bool {
    if !installed(cfg).unwrap_or(false) {
        return false;
    }
    if cfg!(target_os = "linux") {
        linux::systemctl(cfg, &["is-active", "--quiet", SERVICE]).is_ok()
    } else if cfg!(target_os = "macos") {
        macos::job_pid(cfg).ok().flatten().is_some()
    } else {
        false
    }
}

pub fn start_installed(cfg: &OrchConfig) -> Result<bool, String> {
    if cfg.custom_roots {
        return Ok(false);
    }
    if cfg!(target_os = "linux") {
        linux::start_installed(cfg)
    } else if cfg!(target_os = "macos") {
        macos::start_installed(cfg)
    } else {
        Ok(false)
    }
}

/// Executable configured in the installed user service, when this config targets it.
pub fn configured_executable(cfg: &OrchConfig) -> Option<PathBuf> {
    if cfg.custom_roots {
        return None;
    }
    if cfg!(target_os = "linux") {
        linux::configured_executable(cfg)
    } else if cfg!(target_os = "macos") {
        macos::configured_executable(cfg)
    } else {
        None
    }
}

pub fn verify_owner(cfg: &OrchConfig) -> Result<Owner, String> {
    if cfg!(target_os = "linux") {
        linux::verify_owner(cfg)
    } else if cfg!(target_os = "macos") {
        macos::verify_owner(cfg)
    } else {
        Err("user service is unsupported on this platform".into())
    }
}

pub fn check_reload(cfg: &OrchConfig, daemon: Option<u32>) -> Result<(), String> {
    if cfg.custom_roots {
        return Ok(());
    }
    if cfg!(target_os = "linux") {
        linux::check_reload(cfg, daemon)
    } else if cfg!(target_os = "macos") {
        macos::check_reload(cfg, daemon)
    } else {
        Ok(())
    }
}

pub(crate) fn wait_for_owner(
    name: &str,
    timeout: Duration,
    mut probe: impl FnMut() -> Result<Option<(u32, u32)>, String>,
) -> Result<Owner, String> {
    let mut last = Ok(None);
    ccm_core::timing::poll_every(timeout, Duration::from_millis(100), || {
        last = probe();
        matches!(last, Ok(Some((socket, main))) if socket == main && main != 0)
    });
    match last? {
        Some((pid, main)) if pid == main && pid != 0 => Ok(Owner::Service(pid)),
        Some((pid, _)) if pid != 0 => Ok(Owner::OnDemand(pid)),
        _ => Err(format!("{name} enabled, but no daemon owns the socket")),
    }
}
