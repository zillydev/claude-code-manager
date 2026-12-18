use anyhow::{anyhow, bail, Context, Result};
use clap::Subcommand;
use claude_code_manager_orch::{
    client,
    protocol::{LsSpec, Response},
    service::{self, SERVICE, SLICE},
    OrchConfig,
};
use std::{
    fs, io,
    process::{Command, ExitCode},
    time::Duration,
};

#[derive(Debug, Subcommand)]
pub enum Op {
    /// Enable the Linux systemd user service.
    Install {
        #[arg(long, value_name = "SIZE")]
        memory_high: Option<String>,
        #[arg(long, value_name = "SIZE")]
        memory_max: Option<String>,
        /// Keep the user manager running across logouts.
        #[arg(long)]
        enable_linger: bool,
    },
    /// Stop and disable the Linux user service and remove its units.
    Uninstall,
    /// Replace the running daemon while its hosted CLIs keep working.
    Reload {
        #[arg(long)]
        json: bool,
    },
    /// Inspect the socket and live hosts without starting a daemon.
    Status {
        #[arg(long)]
        json: bool,
    },
}

fn systemctl(cfg: &OrchConfig, args: &[&str]) -> Result<()> {
    service::systemctl(cfg, args)
        .map(drop)
        .map_err(|e| anyhow!(e))
}

fn linger() -> Option<bool> {
    let user = std::env::var("USER").ok()?;
    let result = Command::new("loginctl")
        .args(["show-user", &user, "-p", "Linger"])
        .output()
        .ok()?;
    if !result.status.success() {
        return None;
    }
    match String::from_utf8_lossy(&result.stdout).trim() {
        "Linger=yes" => Some(true),
        "Linger=no" => Some(false),
        _ => None,
    }
}

fn install(cfg: &OrchConfig, high: Option<&str>, max: Option<&str>, enable: bool) -> Result<()> {
    let dir = service::unit_dir(cfg).context("HOME is required for user units")?;
    let units = service::render(&std::env::current_exe()?, high, max).map_err(|e| anyhow!(e))?;
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(SLICE), units.slice)?;
    fs::write(dir.join(SERVICE), units.service)?;
    systemctl(cfg, &["daemon-reload"])?;
    systemctl(cfg, &["enable", "--now", SERVICE])?;
    if enable
        && !Command::new("loginctl")
            .arg("enable-linger")
            .status()?
            .success()
    {
        bail!("loginctl enable-linger failed")
    }
    let owner = service::verify_owner(cfg).map_err(|e| anyhow!(e))?;
    println!("Enabled {SERVICE}. Linger={}", yes(linger()));
    match owner {
        service::Owner::Service(pid) => println!("{SERVICE} owns the daemon socket (PID {pid})."),
        service::Owner::OnDemand(pid) => {
            eprintln!("The on-demand daemon (PID {pid}) still owns the socket outside {SLICE}. The service takes over once it exits.");
        }
    }
    Ok(())
}

fn uninstall(cfg: &OrchConfig) -> Result<()> {
    let dir = service::unit_dir(cfg).context("HOME is required for user units")?;
    if dir.join(SERVICE).exists() {
        systemctl(cfg, &["disable", "--now", SERVICE])?;
    }
    for name in [SERVICE, SLICE] {
        if let Err(e) = fs::remove_file(dir.join(name)) {
            if e.kind() != io::ErrorKind::NotFound {
                return Err(e.into());
            }
        }
    }
    systemctl(cfg, &["daemon-reload"])?;
    println!("Removed {SERVICE} and {SLICE}. Linger={}", yes(linger()));
    Ok(())
}

fn yes(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    }
}

fn status(cfg: &OrchConfig, json: bool) -> Result<()> {
    let pid = service::socket_pid(cfg).map_err(|e| anyhow!(e))?;
    let running = pid.is_some();
    let mut hosts = Vec::new();

    if running {
        let spec = LsSpec {
            live: true,
            limit: None,
        };
        let response =
            client::listing(cfg, spec, Some(Duration::from_secs(5))).map_err(|e| anyhow!(e))?;
        match response {
            Response::Listing(list) => hosts = list.sessions,
            Response::Error { message, .. } => bail!("{message}"),
            _ => bail!("unexpected response to daemon status"),
        }
    }
    let linux = cfg!(target_os = "linux");
    let linger = linux.then(linger).flatten();
    let installed = linux && service::installed(cfg).map_err(|e| anyhow!(e))?;
    let active = linux && systemctl(cfg, &["is-active", "--quiet", SERVICE]).is_ok();
    if json {
        println!(
            "{}",
            serde_json::json!({"socket":cfg.socket(),"running":running,"pid":pid,"host_count":hosts.len(),"hosts":hosts,"installed":installed,"active":active,"linger":linger})
        );
    } else {
        println!(
            "Daemon {}   PID {}\nSocket {}\nWarm hosts {}",
            if running { "running" } else { "stopped" },
            pid.map_or_else(|| "-".to_owned(), |p| p.to_string()),
            cfg.socket().display(),
            hosts.len()
        );
        for row in hosts {
            println!(
                "{}  {}  {:?}  {}",
                row.session,
                row.provider.as_str(),
                row.state,
                row.cwd
            );
        }
        if linux {
            println!(
                "Service installed={} active={} Linger={}",
                installed,
                active,
                yes(linger)
            );
        }
    }
    Ok(())
}

pub fn run(op: &Op) -> Result<ExitCode> {
    let cfg = crate::live::config()?;
    match op {
        Op::Status { json } => status(&cfg, *json)?,
        Op::Reload { json } => {
            let result = client::reload(&cfg, &crate::live::starter(&cfg)?);
            if *json {
                match result {
                    Ok(reloaded) => println!("{}", serde_json::json!({"reloaded":reloaded})),
                    Err(message) => {
                        println!("{}", serde_json::to_string(&Response::error(message))?);
                        return Ok(ExitCode::FAILURE);
                    }
                }
            } else if result.map_err(|e| anyhow!(e))? {
                println!("Daemon reloaded.");
            } else {
                println!("No CCM daemon is running.");
            }
        }
        _ if !cfg!(target_os = "linux") => {
            println!("macOS starts the CCM daemon automatically on demand. Service installation and removal are Linux-only.");
        }
        Op::Install {
            memory_high,
            memory_max,
            enable_linger,
        } => {
            install(
                &cfg,
                memory_high.as_deref(),
                memory_max.as_deref(),
                *enable_linger,
            )?;
        }
        Op::Uninstall => uninstall(&cfg)?,
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn install_and_uninstall_call_only_the_requested_user_services() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let dir = sandbox.path();
        let script = dir.join("systemctl");
        fs::write(
            &script,
            "#!/bin/sh\necho \"systemctl $*\" >> calls\nif [ -f takeover ]; then echo 0; else echo $PPID; fi\n",
        )?;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700))?;
        let login = dir.join("loginctl");
        fs::write(
            &login,
            "#!/bin/sh\necho \"loginctl $*\" >> calls\necho Linger=yes\n",
        )?;
        fs::set_permissions(&login, fs::Permissions::from_mode(0o700))?;
        let output = Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--nocapture",
                "--exact",
                "daemon::tests::exercise_units_in_private_path",
            ])
            .env_clear()
            .env("PATH", dir.canonicalize()?)
            .env("USER", "tester")
            .current_dir(dir)
            .output()?;
        assert!(output.status.success(), "{output:?}");
        let notice = String::from_utf8_lossy(&output.stderr);
        assert!(
            notice.contains("on-demand daemon (PID ")
                && notice.contains("takes over once it exits"),
            "{notice}"
        );
        let calls = fs::read_to_string(dir.join("calls"))?;
        let mut commands: Vec<_> = calls.lines().collect();
        commands.dedup();
        assert_eq!(
            commands,
            [
                "systemctl --user daemon-reload",
                "systemctl --user enable --now ccm-daemon.service",
                "systemctl --user show ccm-daemon.service --property=MainPID --value",
                "loginctl show-user tester -p Linger",
                "systemctl --user daemon-reload",
                "systemctl --user enable --now ccm-daemon.service",
                "loginctl enable-linger",
                "systemctl --user show ccm-daemon.service --property=MainPID --value",
                "loginctl show-user tester -p Linger",
                "systemctl --user start ccm-daemon.service",
                "systemctl --user disable --now ccm-daemon.service",
                "systemctl --user daemon-reload",
                "loginctl show-user tester -p Linger"
            ]
        );
        Ok(())
    }

    #[test]
    #[ignore = "invoked by install_and_uninstall_call_only_the_requested_user_services"]
    fn exercise_units_in_private_path() -> Result<()> {
        let root = std::env::current_dir()?;
        if std::env::var_os("PATH").as_deref() != Some(root.as_os_str())
            || !root.join("systemctl").is_file()
        {
            bail!("requires isolated command fixtures")
        }
        let cfg = OrchConfig::in_dir(&root);
        cfg.prepare_runtime().map_err(|e| anyhow!(e))?;
        let _listener = std::os::unix::net::UnixListener::bind(cfg.socket())?;
        fs::create_dir_all(&cfg.state_dir)?;
        fs::write(
            cfg.state_dir.join("live.json"),
            serde_json::json!({"pid":std::process::id(),"sessions":[]}).to_string(),
        )?;
        let dir = service::unit_dir(&cfg).context("missing user directory")?;
        install(&cfg, Some("512M"), Some("1G"), false)?;
        let expected = service::render(&std::env::current_exe()?, Some("512M"), Some("1G"))
            .map_err(|e| anyhow!(e))?;
        assert_eq!(fs::read_to_string(dir.join(SLICE))?, expected.slice);
        assert_eq!(fs::read_to_string(dir.join(SERVICE))?, expected.service);
        fs::write("takeover", "")?;
        install(&cfg, None, None, true)?;
        if cfg!(target_os = "linux") {
            client::spawn_daemon(&cfg, Command::new("must-not-spawn-directly"))
                .map_err(|e| anyhow!(e))?;
        } else {
            assert!(service::start_installed(&cfg).map_err(|e| anyhow!(e))?);
        }
        uninstall(&cfg)?;
        assert!(!service::start_installed(&cfg).map_err(|e| anyhow!(e))?);
        assert!(!dir.join(SLICE).exists() && !dir.join(SERVICE).exists());
        Ok(())
    }
}
