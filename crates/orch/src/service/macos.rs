//! macOS launchd user LaunchAgent (`dev.zilly.ccm-daemon`) that runs `ccm _daemon` in its own coalition.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::{Owner, socket_pid, wait_for_owner};
use crate::OrchConfig;

pub const LABEL: &str = "dev.zilly.ccm-daemon";
pub const PLIST: &str = "dev.zilly.ccm-daemon.plist";

pub fn agent_dir(cfg: &OrchConfig) -> Option<PathBuf> {
    cfg.home
        .as_ref()
        .map(|home| home.join("Library/LaunchAgents"))
}

pub fn plist_path(cfg: &OrchConfig) -> Option<PathBuf> {
    agent_dir(cfg).map(|dir| dir.join(PLIST))
}

pub fn installed(cfg: &OrchConfig) -> Result<bool, String> {
    let Some(path) = plist_path(cfg) else {
        return Ok(false);
    };
    path.try_exists()
        .map_err(|e| format!("checking {PLIST}: {e}"))
}

pub fn domain() -> String {
    format!("gui/{}", ccm_core::transport::local::effective_uid())
}

pub fn target() -> String {
    format!("{}/{LABEL}", domain())
}

pub fn launchctl(args: &[&str]) -> Result<String, String> {
    let output = Command::new("launchctl")
        .args(args)
        .output()
        .map_err(|e| format!("running launchctl: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        let detail = if detail.is_empty() {
            String::from_utf8_lossy(&output.stdout).trim().to_owned()
        } else {
            detail.to_owned()
        };
        return Err(format!(
            "launchctl {} failed ({}) {detail}",
            args.join(" "),
            output.status
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub fn start_installed(cfg: &OrchConfig) -> Result<bool, String> {
    if !installed(cfg)? {
        return Ok(false);
    }
    let svc = target();
    if launchctl(&["kickstart", &svc]).is_ok() {
        return Ok(true);
    }
    let path = plist_path(cfg).ok_or("HOME is required for LaunchAgents")?;
    let path_str = path.to_str().ok_or("LaunchAgent path is not valid UTF-8")?;
    let _ = launchctl(&["bootstrap", &domain(), path_str]);
    launchctl(&["kickstart", &svc])?;
    Ok(true)
}

pub fn configured_executable(cfg: &OrchConfig) -> Option<PathBuf> {
    let xml = std::fs::read_to_string(plist_path(cfg)?).ok()?;
    parse_plist_executable(&xml)
}

pub fn job_pid(_cfg: &OrchConfig) -> Result<Option<u32>, String> {
    let output = Command::new("launchctl")
        .args(["print", &target()])
        .output()
        .map_err(|e| format!("running launchctl: {e}"))?;
    if !output.status.success() {
        return Ok(None);
    }
    Ok(parse_print_pid(&String::from_utf8_lossy(&output.stdout)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedJob {
    pub pid: Option<u32>,
    pub path: Option<PathBuf>,
}

pub fn loaded_job() -> Result<Option<LoadedJob>, String> {
    let output = Command::new("launchctl")
        .args(["print", &target()])
        .output()
        .map_err(|e| format!("running launchctl: {e}"))?;
    if !output.status.success() {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(Some(LoadedJob {
        pid: parse_print_pid(&text),
        path: parse_print_path(&text),
    }))
}

pub(crate) fn check_reload(cfg: &OrchConfig, daemon: Option<u32>) -> Result<(), String> {
    if !cfg.timers.persist && !installed(cfg)? {
        return Ok(());
    }
    let pid = match daemon {
        Some(pid) => pid,
        None => socket_pid(cfg)?.ok_or("no daemon owns the socket")?,
    };
    let loaded = loaded_job()?;
    let fallback = plist_path(cfg);
    check_owner_abandon(pid, loaded, fallback.as_deref(), |path| {
        std::fs::read_to_string(path).map_err(|e| format!("reading {}: {e}", path.display()))
    })
}

fn check_owner_abandon(
    pid: u32,
    loaded: Option<LoadedJob>,
    fallback_plist: Option<&Path>,
    mut read_plist: impl FnMut(&Path) -> Result<String, String>,
) -> Result<(), String> {
    let Some(job) = loaded else {
        return Ok(());
    };
    if job.pid != Some(pid) {
        return Ok(());
    }
    let path = job
        .path
        .as_deref()
        .or(fallback_plist)
        .ok_or_else(|| format!("Cannot safely reload {LABEL} with live sessions (missing plist path). Run `ccm daemon install` first."))?;
    let xml = read_plist(path).map_err(|err| {
        format!("Cannot safely reload {LABEL} with live sessions ({err}). Run `ccm daemon install` first.")
    })?;
    if plist_abandons_process_group(&xml) {
        return Ok(());
    }
    Err(format!(
        "Cannot safely reload {LABEL} with live sessions (AbandonProcessGroup is not true in {}). Run `ccm daemon install` first.",
        path.display()
    ))
}

pub fn verify_owner(cfg: &OrchConfig) -> Result<Owner, String> {
    wait_for_owner(LABEL, Duration::from_secs(2), || {
        let Some(pid) = socket_pid(cfg)? else {
            return Ok(None);
        };
        let main = job_pid(cfg)?.unwrap_or(0);
        Ok(Some((pid, main)))
    })
}

pub fn render(executable: &Path, log_path: &Path) -> Result<String, String> {
    let exe = validated_path(executable, "LaunchAgent executable")?;
    let log = validated_path(log_path, "LaunchAgent log")?;
    let exe = xml_escape(exe);
    let log = xml_escape(log);
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{LABEL}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{exe}</string>
		<string>_daemon</string>
		<string>--persist</string>
		<string>--login-env</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>KeepAlive</key>
	<dict>
		<key>SuccessfulExit</key>
		<false/>
	</dict>
	<key>ThrottleInterval</key>
	<integer>5</integer>
	<key>AbandonProcessGroup</key>
	<true/>
	<key>ProcessType</key>
	<string>Interactive</string>
	<key>StandardErrorPath</key>
	<string>{log}</string>
</dict>
</plist>
"#
    ))
}

fn validated_path<'a>(path: &'a Path, label: &str) -> Result<&'a str, String> {
    path.to_str()
        .filter(|s| path.is_absolute() && !s.contains(char::is_control))
        .ok_or_else(|| format!("invalid {label} path"))
}

fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn xml_unescape(raw: &str) -> String {
    raw.replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}

pub(crate) fn parse_print_pid(output: &str) -> Option<u32> {
    output.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("pid = ")?;
        rest.trim().parse::<u32>().ok().filter(|&pid| pid != 0)
    })
}

pub(crate) fn parse_print_path(output: &str) -> Option<PathBuf> {
    output.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("path = ")?.trim();
        (!rest.is_empty()).then(|| PathBuf::from(rest))
    })
}

pub(crate) fn parse_plist_executable(xml: &str) -> Option<PathBuf> {
    let after_key = xml.split_once("<key>ProgramArguments</key>")?.1;
    let after_array = after_key.split_once("<array>")?.1;
    let in_array = after_array.split_once("</array>")?.0;
    let after_str = in_array.split_once("<string>")?.1;
    let raw = after_str.split_once("</string>")?.0;
    let unescaped = xml_unescape(raw);
    (!unescaped.is_empty()).then(|| PathBuf::from(unescaped))
}

pub(crate) fn plist_abandons_process_group(xml: &str) -> bool {
    let Some((_, after_key)) = xml.split_once("<key>AbandonProcessGroup</key>") else {
        return false;
    };
    let next = after_key.trim_start();
    next.starts_with("<true/>") || next.starts_with("<true />")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plist_escapes_paths_and_round_trips_executable_and_abandon_flag() -> Result<(), String> {
        let exe = Path::new("/Applications/Claude Code Manager & Friends.app/Contents/MacOS/ccm");
        let log = Path::new("/Users/tester/.config/claude-code-manager/orch/daemon.log");
        let plist = render(exe, log)?;
        assert!(plist.contains("<string>dev.zilly.ccm-daemon</string>"));
        assert!(plist.contains("<string>--persist</string>"));
        assert!(plist.contains("<string>--login-env</string>"));
        assert!(plist.contains("Claude Code Manager &amp; Friends.app"));
        assert!(plist_abandons_process_group(&plist));
        assert_eq!(parse_plist_executable(&plist), Some(exe.to_path_buf()));

        assert!(render(Path::new("relative/ccm"), log).is_err());
        assert!(render(exe, Path::new("/tmp/bad\nlog")).is_err());
        Ok(())
    }

    #[test]
    fn launchctl_print_parser_reads_pid_and_plist_path() {
        let sample = "\
gui/501/dev.zilly.ccm-daemon = {\n\
\tactive count = 1\n\
\tpath = /Users/tester/Library/LaunchAgents/dev.zilly.ccm-daemon.plist\n\
\tstate = running\n\
\tpid = 40172\n\
}\n";
        assert_eq!(parse_print_pid(sample), Some(40172));
        assert_eq!(
            parse_print_path(sample),
            Some(PathBuf::from(
                "/Users/tester/Library/LaunchAgents/dev.zilly.ccm-daemon.plist"
            ))
        );
        assert_eq!(parse_print_pid("\tstate = not running\n"), None);
    }

    #[test]
    fn only_an_owning_job_with_abandon_process_group_allows_live_reload() {
        let safe = render(Path::new("/bin/ccm"), Path::new("/tmp/daemon.log")).unwrap();
        let unsafe_plist = safe.replace("<key>AbandonProcessGroup</key>\n\t<true/>", "");
        let path = PathBuf::from("/Users/tester/Library/LaunchAgents/dev.zilly.ccm-daemon.plist");

        // Owning job with AbandonProcessGroup=true -> allowed.
        let owned = LoadedJob {
            pid: Some(45),
            path: Some(path.clone()),
        };
        assert!(check_owner_abandon(45, Some(owned.clone()), None, |_| Ok(safe.clone())).is_ok());
        // Owning job without AbandonProcessGroup -> refused.
        assert!(
            check_owner_abandon(45, Some(owned.clone()), None, |_| Ok(unsafe_plist.clone()))
                .is_err_and(
                    |why| why.contains("AbandonProcessGroup") && why.contains("ccm daemon install")
                )
        );
        // Unreadable plist for owning job -> refused.
        assert!(
            check_owner_abandon(45, Some(owned.clone()), None, |_| Err("missing".into())).is_err()
        );
        // Different PID (on-demand daemon) -> allowed without reading plist.
        assert!(
            check_owner_abandon(46, Some(owned), None, |_| {
                panic!("on-demand daemon should not inspect LaunchAgent plist")
            })
            .is_ok()
        );
        // No loaded job -> allowed.
        assert!(
            check_owner_abandon(46, None, None, |_| {
                panic!("unloaded job should not inspect plist")
            })
            .is_ok()
        );
    }
}
