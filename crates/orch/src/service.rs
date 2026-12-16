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

pub fn verify_owner(cfg: &OrchConfig) -> Result<Owner, String> {
    wait_for_owner(Duration::from_secs(2), || {
        let Some(pid) = socket_pid(cfg)? else {
            return Ok(None);
        };
        let main = systemctl(cfg, &["show", SERVICE, "--property=MainPID", "--value"])?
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
            "[Unit]\nDescription=Claude Code Manager daemon\n\n[Service]\nType=simple\nExecStart=\"/home/ccm tester/100%%/ccm\" _daemon --persist\nSlice=ccm.slice\nRestart=on-failure\nRestartSec=5s\n\n[Install]\nWantedBy=default.target\n"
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
