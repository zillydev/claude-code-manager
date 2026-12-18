//! User units bind one foreground daemon and its workers to a shared memory budget.
use crate::OrchConfig;
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

pub const SERVICE: &str = "ccm-daemon.service";
pub const SLICE: &str = "ccm.slice";

pub fn unit_dir(cfg: &OrchConfig) -> Option<PathBuf> {
    cfg.home
        .as_ref()
        .map(|home| home.join(".config/systemd/user"))
}

pub fn installed(cfg: &OrchConfig) -> Result<bool, String> {
    let Some(dir) = unit_dir(cfg) else {
        return Ok(false);
    };
    dir.join(SERVICE)
        .try_exists()
        .map_err(|e| format!("checking {SERVICE}: {e}"))
}

pub fn start_installed(cfg: &OrchConfig) -> Result<bool, String> {
    if !installed(cfg)? {
        return Ok(false);
    }
    systemctl(cfg, &["start", SERVICE])?;
    Ok(true)
}

pub fn systemctl(cfg: &OrchConfig, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("systemctl");
    if let Some(runtime) = cfg.runtime_dir.parent()
        && cfg.runtime_dir.ends_with("claude-code-manager")
        && ccm_core::transport::local::verify_runtime(runtime).is_ok()
    {
        cmd.env("XDG_RUNTIME_DIR", runtime);
    }
    let output = cmd
        .arg("--user")
        .args(args)
        .output()
        .map_err(|e| format!("running systemctl --user: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "systemctl --user {} failed ({}) {}",
            args.join(" "),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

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

fn property(cfg: &OrchConfig, name: &str) -> Result<String, String> {
    systemctl(
        cfg,
        &["show", SERVICE, &format!("--property={name}"), "--value"],
    )
}

pub(crate) fn check_reload(cfg: &OrchConfig, daemon: Option<u32>) -> Result<(), String> {
    if !cfg!(target_os = "linux") || (!cfg.timers.persist && !installed(cfg)?) {
        return Ok(());
    }
    let pid = match daemon {
        Some(pid) => pid,
        None => socket_pid(cfg)?.ok_or("no daemon owns the socket")?,
    };
    check_owner_mode(pid, |key| property(cfg, key))
}

fn check_owner_mode(
    pid: u32,
    mut read: impl FnMut(&str) -> Result<String, String>,
) -> Result<(), String> {
    let main = read("MainPID").and_then(|value| {
        value
            .trim()
            .parse::<u32>()
            .map_err(|e| format!("invalid MainPID: {e}"))
    });
    if matches!(main,Ok(main) if main!=pid) {
        return Ok(());
    }
    // An installed unit can predate the running binary. Only the manager knows the effective policy.
    let mode = main.and_then(|_| read("KillMode"));
    if matches!(&mode, Ok(value) if value.trim()=="process") {
        return Ok(());
    }
    let detail = match mode {
        Ok(value) if !value.trim().is_empty() => format!("KillMode={value}"),
        Ok(_) => "missing KillMode".into(),
        Err(error) => error,
    };
    Err(format!(
        "Cannot safely reload {SERVICE} with live sessions ({detail}). Run `ccm daemon install` to set KillMode=process first."
    ))
}

pub fn verify_owner(cfg: &OrchConfig) -> Result<Owner, String> {
    wait_for_owner(Duration::from_secs(2), || {
        let Some(pid) = socket_pid(cfg)? else {
            return Ok(None);
        };
        let main = property(cfg, "MainPID")?
            .parse::<u32>()
            .map_err(|e| format!("invalid service MainPID: {e}"))?;
        Ok(Some((pid, main)))
    })
}

fn wait_for_owner(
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
        _ => Err(format!("{SERVICE} enabled, but no daemon owns the socket")),
    }
}

pub struct Units {
    pub service: String,
    pub slice: String,
}

fn size(raw: Option<&str>) -> Result<&str, String> {
    let value = raw.unwrap_or("infinity");
    let digits = value
        .strip_suffix(['K', 'M', 'G', 'T', 'P', 'E', '%'])
        .unwrap_or(value);
    if value == "infinity"
        || (!digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
            && digits
                .parse::<u64>()
                .is_ok_and(|n| !value.ends_with('%') || n <= 100))
    {
        return Ok(value);
    }
    Err(format!(
        "invalid memory limit {value:?}, use bytes, a size like 4G, a percentage or infinity"
    ))
}

pub fn render(executable: &Path, high: Option<&str>, max: Option<&str>) -> Result<Units, String> {
    let path = executable
        .to_str()
        .filter(|s| executable.is_absolute() && !s.contains(char::is_control))
        .ok_or("invalid systemd executable path")?;
    let path = path
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    let service = format!(
        r#"[Unit]
Description=Claude Code Manager daemon

[Service]
Type=simple
ExecStart="{path}" _daemon --persist
Slice=ccm.slice
KillMode=process
Restart=on-failure
RestartSec=5s

[Install]
WantedBy=default.target
"#
    );
    let slice = format!(
        "[Unit]\nDescription=Claude Code Manager workers\n\n[Slice]\nMemoryHigh={}\nMemoryMax={}\n",
        size(high)?,
        size(max)?
    );
    Ok(Units { service, slice })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_owning_services_effective_process_mode_allows_live_reload() {
        for mode in [
            Ok("process"),
            Ok("control-group"),
            Ok("mixed"),
            Ok(""),
            Err("unavailable"),
        ] {
            let result = check_owner_mode(45, |key| match key {
                "MainPID" => Ok("45".into()),
                "KillMode" => mode.map(str::to_owned).map_err(str::to_owned),
                _ => panic!("unexpected property"),
            });
            if mode == Ok("process") {
                assert!(result.is_ok());
            } else {
                assert!(
                    result.is_err_and(|why| why.contains("ccm daemon install")),
                    "an unsafe or unknown KillMode must preserve the shim"
                );
            }
        }
        assert!(
            check_owner_mode(46, |key| {
                assert_eq!(key, "MainPID");
                Ok("45".into())
            })
            .is_ok(),
            "an on-demand daemon is outside the unit"
        );
        assert!(check_owner_mode(45, |_| Err("no user manager".into())).is_err());
    }

    #[test]
    fn a_unit_is_ready_only_when_it_owns_the_socket() -> Result<(), String> {
        let mut samples = [None, Some((71, 0)), Some((71, 72)), Some((72, 72))].into_iter();
        let owner = wait_for_owner(Duration::from_secs(2), || Ok(samples.next().flatten()))?;
        assert_eq!(owner, Owner::Service(72));
        assert_eq!(
            wait_for_owner(Duration::ZERO, || Ok(Some((71, 72))))?,
            Owner::OnDemand(71)
        );
        assert!(wait_for_owner(Duration::ZERO, || Ok(None)).is_err());
        Ok(())
    }

    #[test]
    fn units_quote_the_binary_and_bound_the_whole_slice() -> Result<(), String> {
        let units = render(
            Path::new("/home/ccm tester/100%/ccm"),
            Some("2G"),
            Some("3G"),
        )?;
        assert_eq!(
            units.service,
            "[Unit]\nDescription=Claude Code Manager daemon\n\n[Service]\nType=simple\nExecStart=\"/home/ccm tester/100%%/ccm\" _daemon --persist\nSlice=ccm.slice\nKillMode=process\nRestart=on-failure\nRestartSec=5s\n\n[Install]\nWantedBy=default.target\n"
        );
        assert_eq!(
            units.slice,
            "[Unit]\nDescription=Claude Code Manager workers\n\n[Slice]\nMemoryHigh=2G\nMemoryMax=3G\n"
        );
        let exe = Path::new("/bin/ccm");
        assert!(
            render(exe, None, None)?
                .slice
                .ends_with("MemoryHigh=infinity\nMemoryMax=infinity\n")
        );
        for value in ["", "-1", "1G\nMemoryMax=2G", "101%"] {
            assert!(render(exe, Some(value), None).is_err());
        }
        Ok(())
    }
}
