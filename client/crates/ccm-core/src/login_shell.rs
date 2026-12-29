//! The environment the user's own shell gives the programs they start in it.

use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use crate::timing;
use crate::util::thread;

/// Environment variables, name then value.
pub type Vars = Vec<(String, String)>;

/// The login profile's, where Homebrew's shellenv and the user's exports live.
pub fn login() -> Option<Vars> {
    let own = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect();
    let shell = shell(&own);
    ask(shell, words(shell, false), &own, timing::LOGIN_SHELL)
}

/// What the user's terminal starts programs with: an interactive shell reads files a login shell alone skips (`.zshrc`).
/// `from` is what the shell itself is started with. The login profile's where the interactive one fails.
pub fn terminal(from: &BTreeMap<String, String>) -> Option<Vars> {
    let shell = shell(from);
    [true, false].into_iter().find_map(|interactive| ask(shell, words(shell, interactive), from, timing::TERMINAL_SHELL))
}

/// The user's, as `SHELL` names it.
fn shell(env: &BTreeMap<String, String>) -> &str {
    env.get("SHELL").filter(|s| !s.is_empty()).map_or("/bin/zsh", String::as_str)
}

/// What comes before the command. Nushell takes no two short flags in one word.
fn words(shell: &str, interactive: bool) -> &'static [&'static str] {
    match (is_nushell(shell), interactive) {
        (false, true) => &["-ilc"],
        (false, false) => &["-lc"],
        (true, true) => &["-i", "-l", "-c"],
        (true, false) => &["-l", "-c"],
    }
}

fn is_nushell(shell: &str) -> bool {
    Path::new(shell).file_name().is_some_and(|name| name == "nu")
}

/// Stands before and after the variables, to skip whatever a profile prints.
const MARK: u8 = 1;

/// Runs `shell` in `env` with `args` and a command that prints what it made of that; `None` when that does not come
/// `within` the limit.
fn ask(shell: &str, args: &[&str], env: &BTreeMap<String, String>, within: Duration) -> Option<Vars> {
    // Nushell has an `env` and a `printf` of its own.
    let own = if is_nushell(shell) { "^" } else { "" };
    let print = format!(r"{own}/usr/bin/printf '\001'; {own}/usr/bin/env -0; {own}/usr/bin/printf '\001'");
    let mut command = Command::new(shell);
    command.args(args).arg(print).env_clear().envs(env).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    // SAFETY: setsid(2) is async-signal-safe, takes nothing and touches no memory of ours.
    unsafe {
        // Off any terminal of ours, which an interactive shell would otherwise try to take over and be stopped for.
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = command.spawn().ok()?;
    let pid = i32::try_from(child.id()).ok()?;
    let mut out = child.stdout.take()?;
    let (printed, print) = mpsc::channel();
    thread("ccm-shell-env", move || {
        // Up to the closing mark: what the profile left running may hold stdout open for good.
        let (mut all, mut piece) = (Vec::new(), [0; 4096]);
        while let Ok(n @ 1..) = out.read(&mut piece) {
            all.extend_from_slice(&piece[..n]);
            if all.iter().filter(|b| **b == MARK).count() > 1 {
                break;
            }
        }
        printed.send(all).ok();
        child.wait().ok();
    })
    .ok()?;
    let Ok(all) = print.recv_timeout(within) else {
        // SAFETY: kill(2) on the session the shell leads, which nobody reaped as it said nothing yet; it touches no memory.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
        return None;
    };
    parse(&String::from_utf8_lossy(&all))
}

/// The variables between the marks, `NAME=value` each ended by a NUL.
fn parse(printed: &str) -> Option<Vars> {
    let mut parts = printed.split(char::from(MARK)).skip(1);
    let (body, _closed) = (parts.next()?, parts.next()?);
    let vars: Vars = body
        .split('\0')
        .filter_map(|entry| entry.split_once('='))
        .filter(|(k, _)| !k.is_empty())
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    (!vars.is_empty()).then_some(vars)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::*;

    const LONG: Duration = Duration::from_secs(60);

    /// A shell that ignores its flags, runs `profile`, then its last argument.
    fn stand_in(dir: &Path, profile: &str) -> String {
        let path: PathBuf = dir.join("shell");
        std::fs::write(&path, format!("#!/bin/sh\n{profile}\nfor last; do :; done\neval \"$last\"\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.display().to_string()
    }

    fn env(vars: &[(&str, &str)]) -> BTreeMap<String, String> {
        vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    fn value<'a>(vars: &'a Vars, key: &str) -> Option<&'a str> {
        vars.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    #[test]
    fn a_shell_prints_every_variable_between_its_marks() {
        let printed = "profile chatter\u{1}PATH=/a:/b\0AGY_CLI_AUTO_COMPACT_OVERRIDE=100%\0MULTI=x\ny=z\0\u{1}more";
        let vars = parse(printed).unwrap();
        let names: Vec<&str> = vars.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["PATH", "AGY_CLI_AUTO_COMPACT_OVERRIDE", "MULTI"]);
        assert_eq!(vars[2].1, "x\ny=z", "a value keeps its newlines and `=`");
        assert_eq!(parse("no marks"), None);
        assert_eq!(parse("\u{1}PATH=/a\0"), None, "cut before its end");
    }

    #[test]
    fn a_profile_that_leaves_something_running_or_reads_its_input_holds_nothing_up() {
        let dir = tempfile::tempdir().unwrap();
        let shell = stand_in(dir.path(), "echo hello; /bin/sleep 60 & read answer; export FROM_PROFILE=\"é 1\"; unset HOME");
        let from = env(&[("HOME", "/h"), ("KEPT", "1")]);
        let vars = ask(&shell, &["-ilc"], &from, LONG).unwrap();
        assert_eq!((value(&vars, "FROM_PROFILE"), value(&vars, "HOME"), value(&vars, "KEPT")), (Some("é 1"), None, Some("1")));
        assert_eq!(value(&vars, "CARGO_MANIFEST_DIR"), None, "nothing of this process's own");
    }

    #[test]
    fn a_terminals_environment_is_the_interactive_shells_and_else_the_login_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let said = |profile: &str| {
            let vars = terminal(&env(&[("SHELL", &stand_in(dir.path(), profile))]));
            vars.and_then(|vars| value(&vars, "READ").map(str::to_owned))
        };
        assert_eq!(said("export READ=$1").as_deref(), Some("-ilc"));
        assert_eq!(said("[ $1 = -lc ] || exit 1; export READ=$1").as_deref(), Some("-lc"), "one whose .zshrc fails");
        let named = |name: &str| shell(&env(&[("SHELL", name)])).to_owned();
        assert_eq!((shell(&env(&[])), named(""), named("/bin/bash")), ("/bin/zsh", "/bin/zsh".into(), "/bin/bash".into()));
        assert_eq!(words("/opt/homebrew/bin/nu", true), ["-i", "-l", "-c"]);
    }

    #[test]
    fn a_shell_that_hangs_is_ended_with_all_it_started() {
        let dir = tempfile::tempdir().unwrap();
        let pids = dir.path().join("pids");
        let shell = stand_in(dir.path(), &format!("/bin/sleep 600 & echo $$ $! > {}; wait", pids.display()));
        let mut started: Vec<i32> = Vec::new();
        // A busy machine may need longer than the first limit to get to the profile at all.
        for limit in [500, 5_000, 50_000] {
            assert_eq!(ask(&shell, &["-lc"], &env(&[]), Duration::from_millis(limit)), None);
            started = std::fs::read_to_string(&pids).unwrap_or_default().split_whitespace().map(|p| p.parse().unwrap()).collect();
            if !started.is_empty() {
                break;
            }
        }
        assert_eq!(started.len(), 2);
        assert!(timing::poll_until(LONG, || started.iter().all(|pid| !crate::process::process_alive(*pid))), "{started:?} live");
        assert_eq!(ask("/nowhere/sh", &["-lc"], &env(&[]), LONG), None);
        assert_eq!(ask(&stand_in(dir.path(), "exit 3"), &["-lc"], &env(&[]), LONG), None, "one that ended without a word");
    }

    /// The shell runs in a session of its own: it has no terminal to be stopped on.
    #[test]
    fn the_shell_leads_a_session_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let shell = stand_in(dir.path(), "export GROUP=$(/bin/ps -o pgid= -p $$) OWN=$$");
        let vars = ask(&shell, &["-ilc"], &env(&[]), LONG).unwrap();
        assert_eq!(value(&vars, "GROUP").map(str::trim), value(&vars, "OWN"));
    }
}
