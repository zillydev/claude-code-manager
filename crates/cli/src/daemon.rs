use anyhow::{anyhow, bail, Context, Result};
use clap::Subcommand;
use claude_code_manager_orch::{
    client,
    protocol::{LsSpec, Response},
    service::{self, macos, SERVICE, SLICE},
    OrchConfig,
};
use std::{
    fs, io,
    process::{Command, ExitCode},
    time::Duration,
};

#[derive(Debug, Subcommand)]
pub enum Op {
    /// Install and enable the OS user service (launchd LaunchAgent on macOS, systemd user unit on Linux).
    Install {
        /// Soft memory limit for the Linux systemd slice (Linux only).
        #[arg(long, value_name = "SIZE")]
        memory_high: Option<String>,
        /// Hard memory limit for the Linux systemd slice (Linux only).
        #[arg(long, value_name = "SIZE")]
        memory_max: Option<String>,
        /// Keep the Linux user manager running across logouts (Linux only).
        #[arg(long)]
        enable_linger: bool,
    },
    /// Stop and disable the OS user service and remove its unit/plist.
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

fn install_linux(
    cfg: &OrchConfig,
    high: Option<&str>,
    max: Option<&str>,
    enable: bool,
) -> Result<()> {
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
    let owner = service::linux::verify_owner(cfg).map_err(|e| anyhow!(e))?;
    println!("Enabled {SERVICE}. Linger={}", yes(linger()));
    match owner {
        service::Owner::Service(pid) => println!("{SERVICE} owns the daemon socket (PID {pid})."),
        service::Owner::OnDemand(pid) => {
            eprintln!("The on-demand daemon (PID {pid}) still owns the socket outside {SLICE}. The service takes over once it exits.");
        }
    }
    Ok(())
}

fn uninstall_linux(cfg: &OrchConfig) -> Result<()> {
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

fn has_live_hosts(cfg: &OrchConfig) -> bool {
    if claude_code_manager_orch::scheduler::live(cfg) {
        return true;
    }
    let spec = LsSpec {
        live: true,
        limit: Some(1),
    };
    !matches!(
        client::listing(cfg, spec, Some(Duration::from_secs(2))),
        Ok(Response::Listing(list)) if list.sessions.is_empty()
    )
}

fn install_macos(
    cfg: &OrchConfig,
    high: Option<&str>,
    max: Option<&str>,
    enable_linger: bool,
) -> Result<()> {
    if high.is_some() || max.is_some() || enable_linger {
        bail!("--memory-high, --memory-max, and --enable-linger are Linux-only (systemd).");
    }
    let dir = macos::agent_dir(cfg).context("HOME is required for LaunchAgents")?;
    let plist_path = dir.join(macos::PLIST);
    fs::create_dir_all(&cfg.state_dir)?;
    let log_path = cfg.state_dir.join("daemon.log");
    let plist = macos::render(&std::env::current_exe()?, &log_path).map_err(|e| anyhow!(e))?;

    let loaded_before = macos::loaded_job().map_err(|e| anyhow!(e))?;
    let socket_before = service::socket_pid(cfg).map_err(|e| anyhow!(e))?;
    let owned_before = loaded_before
        .as_ref()
        .and_then(|job| job.pid)
        .is_some_and(|p| Some(p) == socket_before);
    let on_demand_before = socket_before.is_some() && !owned_before;
    // Check before overwriting the plist so an older LaunchAgent without AbandonProcessGroup is never booted out under live sessions.
    let safe_to_bootout =
        !owned_before || service::check_reload(cfg, socket_before).is_ok() || !has_live_hosts(cfg);

    fs::create_dir_all(&dir)?;
    fs::write(&plist_path, plist)?;
    let plist_str = plist_path
        .to_str()
        .context("LaunchAgent path is not valid UTF-8")?;
    let domain = macos::domain();
    let target = macos::target();

    if owned_before && !safe_to_bootout {
        eprintln!(
            "Updated {} on disk, but the running {} job predates AbandonProcessGroup and still hosts live sessions. \
             It will pick up the updated plist once those sessions finish and the daemon exits.",
            plist_path.display(),
            macos::LABEL
        );
        return Ok(());
    }

    if loaded_before.is_some() {
        let _ = macos::launchctl(&["bootout", &target]);
    }
    macos::launchctl(&["bootstrap", &domain, plist_str]).map_err(|e| anyhow!(e))?;
    if on_demand_before {
        // Live-migrate an existing on-demand daemon (e.g. inside Claude Code Manager.app's coalition) into launchd.
        if let Ok(starter) = crate::live::starter(cfg) {
            let _ = client::reload(cfg, &starter);
        }
    } else {
        macos::launchctl(&["kickstart", &target]).map_err(|e| anyhow!(e))?;
    }

    let owner = macos::verify_owner(cfg).map_err(|e| anyhow!(e))?;
    println!("Enabled {} ({}).", macos::LABEL, plist_path.display());
    match owner {
        service::Owner::Service(pid) => {
            println!("{} owns the daemon socket (PID {pid}).", macos::LABEL);
        }
        service::Owner::OnDemand(pid) => {
            eprintln!(
                "The on-demand daemon (PID {pid}) still owns the socket outside {}. \
                 Run `ccm daemon reload` or wait for it to exit so the LaunchAgent takes over.",
                macos::LABEL
            );
        }
    }
    Ok(())
}

fn uninstall_macos(cfg: &OrchConfig) -> Result<()> {
    let dir = macos::agent_dir(cfg).context("HOME is required for LaunchAgents")?;
    let path = dir.join(macos::PLIST);
    let _ = macos::launchctl(&["bootout", &macos::target()]);
    if let Err(e) = fs::remove_file(&path) {
        if e.kind() != io::ErrorKind::NotFound {
            return Err(e.into());
        }
    }
    println!("Removed {}.", macos::LABEL);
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
    let macos = cfg!(target_os = "macos");
    let linger = linux.then(linger).flatten();
    let installed = (linux || macos) && service::installed(cfg).map_err(|e| anyhow!(e))?;
    let active = (linux || macos) && service::active(cfg);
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
        } else if macos {
            println!(
                "LaunchAgent {} installed={} active={}",
                macos::LABEL,
                installed,
                active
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
        Op::Install {
            memory_high,
            memory_max,
            enable_linger,
        } if cfg!(target_os = "linux") => {
            install_linux(
                &cfg,
                memory_high.as_deref(),
                memory_max.as_deref(),
                *enable_linger,
            )?;
        }
        Op::Install {
            memory_high,
            memory_max,
            enable_linger,
        } if cfg!(target_os = "macos") => {
            install_macos(
                &cfg,
                memory_high.as_deref(),
                memory_max.as_deref(),
                *enable_linger,
            )?;
        }
        Op::Uninstall if cfg!(target_os = "linux") => uninstall_linux(&cfg)?,
        Op::Uninstall if cfg!(target_os = "macos") => uninstall_macos(&cfg)?,
        Op::Install { .. } | Op::Uninstall => {
            println!("Service installation and removal are supported on macOS and Linux.");
        }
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
        let listener = std::os::unix::net::UnixListener::bind(cfg.socket())?;
        // Answer Reload with an error so the first install exercises the Owner::OnDemand handover path without blocking.
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Write};
            while let Ok((stream, _)) = listener.accept() {
                let mut reader = BufReader::new(&stream);
                let mut req = String::new();
                if reader.read_line(&mut req).is_ok() && !req.is_empty() {
                    let mut writer = &stream;
                    let _ = writeln!(writer, "{{\"type\":\"error\",\"message\":\"unsupported\"}}");
                }
            }
        });
        fs::create_dir_all(&cfg.state_dir)?;
        fs::write(
            cfg.state_dir.join("live.json"),
            serde_json::json!({"pid":std::process::id(),"sessions":[]}).to_string(),
        )?;
        let dir = service::unit_dir(&cfg).context("missing user directory")?;
        install_linux(&cfg, Some("512M"), Some("1G"), false)?;
        let expected = service::render(&std::env::current_exe()?, Some("512M"), Some("1G"))
            .map_err(|e| anyhow!(e))?;
        assert_eq!(fs::read_to_string(dir.join(SLICE))?, expected.slice);
        assert_eq!(fs::read_to_string(dir.join(SERVICE))?, expected.service);
        fs::write("takeover", "")?;
        install_linux(&cfg, None, None, true)?;
        if cfg!(target_os = "linux") {
            client::spawn_daemon(&cfg, Command::new("must-not-spawn-directly"))
                .map_err(|e| anyhow!(e))?;
        } else {
            assert!(service::linux::start_installed(&cfg).map_err(|e| anyhow!(e))?);
        }
        uninstall_linux(&cfg)?;
        assert!(!service::linux::start_installed(&cfg).map_err(|e| anyhow!(e))?);
        assert!(!dir.join(SLICE).exists() && !dir.join(SERVICE).exists());
        Ok(())
    }

    #[test]
    fn macos_install_and_uninstall_manage_launch_agent_via_launchctl() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let dir = sandbox.path();
        let script = dir.join("launchctl");
        fs::write(
            &script,
            "#!/bin/sh\n\
             echo \"launchctl $*\" >> calls\n\
             if [ \"$1\" = \"print\" ]; then\n\
               if [ -f loaded ]; then\n\
                 echo \"gui/501/dev.zilly.ccm-daemon = {\"\n\
                 echo \"	path = $PWD/home/Library/LaunchAgents/dev.zilly.ccm-daemon.plist\"\n\
                 if [ -f owned ]; then echo \"	pid = $PPID\"; fi\n\
                 echo \"}\"\n\
                 exit 0\n\
               fi\n\
               exit 113\n\
             fi\n\
             if [ \"$1\" = \"bootstrap\" ]; then : > loaded; exit 0; fi\n\
             if [ \"$1\" = \"bootout\" ]; then rm -f loaded; exit 0; fi\n\
             if [ \"$1\" = \"kickstart\" ]; then [ -f loaded ] && exit 0 || exit 113; fi\n\
             exit 0\n",
        )?;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700))?;
        let output = Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--nocapture",
                "--exact",
                "daemon::tests::exercise_macos_agent_in_private_path",
            ])
            .env_clear()
            .env("PATH", dir.canonicalize()?)
            .current_dir(dir)
            .output()?;
        assert!(output.status.success(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("on-demand daemon (PID ") && stderr.contains("dev.zilly.ccm-daemon"),
            "{stderr}"
        );
        let calls = fs::read_to_string(dir.join("calls"))?;
        let domain = macos::domain();
        let target = macos::target();
        let plist = dir
            .canonicalize()?
            .join("home/Library/LaunchAgents")
            .join(macos::PLIST);
        assert!(calls.contains(&format!("launchctl bootstrap {domain} {}", plist.display())));
        assert!(calls.contains(&format!("launchctl kickstart {target}")));
        assert!(calls.contains(&format!("launchctl bootout {target}")));
        Ok(())
    }

    #[test]
    #[ignore = "invoked by macos_install_and_uninstall_manage_launch_agent_via_launchctl"]
    fn exercise_macos_agent_in_private_path() -> Result<()> {
        let root = std::env::current_dir()?;
        if std::env::var_os("PATH").as_deref() != Some(root.as_os_str())
            || !root.join("launchctl").is_file()
        {
            bail!("requires isolated launchctl fixture")
        }
        let cfg = OrchConfig::in_dir(&root);
        cfg.prepare_runtime().map_err(|e| anyhow!(e))?;
        let listener = std::os::unix::net::UnixListener::bind(cfg.socket())?;
        // Answer Reload with an error so the first install exercises the Owner::OnDemand handover path without blocking.
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Write};
            while let Ok((stream, _)) = listener.accept() {
                let mut reader = BufReader::new(&stream);
                let mut req = String::new();
                if reader.read_line(&mut req).is_ok() && !req.is_empty() {
                    let mut writer = &stream;
                    let _ = writeln!(writer, "{{\"type\":\"error\",\"message\":\"unsupported\"}}");
                }
            }
        });
        fs::create_dir_all(&cfg.state_dir)?;
        fs::write(
            cfg.state_dir.join("live.json"),
            serde_json::json!({"pid":std::process::id(),"sessions":[]}).to_string(),
        )?;

        // Linux-only flags must be rejected on macOS.
        assert!(install_macos(&cfg, Some("1G"), None, false).is_err());
        assert!(install_macos(&cfg, None, None, true).is_err());

        // First install while socket is owned by an un-reloaded on-demand process -> reports OnDemand.
        install_macos(&cfg, None, None, false)?;
        let plist_path = macos::plist_path(&cfg).context("missing plist path")?;
        let expected = macos::render(&std::env::current_exe()?, &cfg.state_dir.join("daemon.log"))
            .map_err(|e| anyhow!(e))?;
        assert_eq!(fs::read_to_string(&plist_path)?, expected);

        // Once the LaunchAgent owns the socket, reinstall succeeds cleanly and spawn_daemon delegates to launchctl.
        fs::write("owned", "")?;
        install_macos(&cfg, None, None, false)?;
        if cfg!(target_os = "macos") {
            client::spawn_daemon(&cfg, Command::new("must-not-spawn-directly"))
                .map_err(|e| anyhow!(e))?;
            // A custom_roots override must never delegate to the user's LaunchAgent.
            let mut isolated = cfg.clone();
            isolated.custom_roots = true;
            assert!(!service::start_installed(&isolated).map_err(|e| anyhow!(e))?);
        } else {
            assert!(macos::start_installed(&cfg).map_err(|e| anyhow!(e))?);
        }

        uninstall_macos(&cfg)?;
        assert!(!macos::start_installed(&cfg).map_err(|e| anyhow!(e))?);
        assert!(!plist_path.exists());
        Ok(())
    }
}
