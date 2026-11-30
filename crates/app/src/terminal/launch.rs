use std::path::PathBuf;
use std::sync::OnceLock;

/// Where a session's CLI will be started from: the program to run and the
/// PATH to run it with.
#[derive(Debug, Clone, PartialEq)]
pub struct Entrypoint {
    pub program: String,
    /// PATH for the child, when it must differ from the inherited one.
    pub path: Option<String>,
}

/// Directories to look in when `claude` is on neither PATH we can ask for —
/// the standard install locations. `~` is expanded against HOME.
const CLAUDE_FALLBACK_DIRS: &[&str] =
    &["~/.local/bin", "~/.claude/local", "/opt/homebrew/bin", "/usr/local/bin"];

/// The first directory of `path` (colon-separated) holding an executable
/// `name`. Pure — the PATH string is passed in, so this is testable without
/// touching the environment.
fn which_in(path: &str, name: &str) -> Option<std::path::PathBuf> {
    path.split(':').filter(|d| !d.is_empty()).find_map(|dir| {
        let p = std::path::Path::new(dir).join(name);
        is_executable(&p).then_some(p)
    })
}

pub(crate) fn is_executable(p: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|md| md.is_file() && md.permissions().mode() & 0o111 != 0)
}

/// Resolve how to start claude, and with what PATH: the user's `claude-tracked` wrapper when present, else [`find_claude`].
pub(crate) fn resolve_entrypoint() -> Result<Entrypoint, String> {
    // The user's own wrapper, if present, wins — it execs claude after adding
    // window-tracking env (see the claude-tracked script).
    if let Some(home) = std::env::var_os("HOME") {
        let wrapper = std::path::Path::new(&home).join(".local/bin/claude-tracked");
        if wrapper.is_file() {
            return Ok(Entrypoint {
                program: wrapper.to_string_lossy().into_owned(),
                path: login_path(),
            });
        }
    }

    find_claude()
}

/// The real `claude` executable and the PATH it needs, never the `claude-tracked` wrapper.
pub(crate) fn find_claude() -> Result<Entrypoint, String> {
    find_program("claude", CLAUDE_FALLBACK_DIRS).ok_or_else(|| {
        format!(
            "couldn't find the `claude` executable.\r\n\
             Looked on your login-shell PATH, your interactive shell PATH, and in {}.\r\n\
             If claude is installed elsewhere, add its directory to PATH in ~/.zprofile \
             (a GUI app can't see ~/.zshrc), then relaunch the app.",
            CLAUDE_FALLBACK_DIRS.join(", ")
        )
    })
}

/// A CLI's executable and the PATH it needs.
///
/// A GUI app inherits launchd's minimal PATH, so ccm asks a LOGIN shell for the
/// real one (see [`login_path`]). That misses a common case: `zsh -lc` reads
/// `.zprofile` but NOT `.zshrc`, and `.zshrc` is exactly where native
/// installers, nvm, fnm and asdf put their PATH.
///
/// So: try the login PATH, then an INTERACTIVE login shell's PATH (which does
/// read `.zshrc`), then the standard install directories. Whichever wins also
/// supplies the child's PATH, so the CLI's own subprocesses resolve too.
pub(crate) fn find_program(name: &str, fallback_dirs: &[&str]) -> Option<Entrypoint> {
    for path in [login_path(), interactive_path()].into_iter().flatten() {
        if which_in(&path, name).is_some() {
            return Some(Entrypoint { program: name.into(), path: Some(path) });
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    fallback_dirs.iter().find_map(|dir| {
        let dir = dir.replacen('~', &home, 1);
        let found = which_in(&dir, name)?;
        // Put its directory on PATH too, so anything it shells out to from the same install resolves.
        let base = login_path().unwrap_or_else(|| "/usr/bin:/bin".into());
        Some(Entrypoint { program: found.to_string_lossy().into_owned(), path: Some(format!("{dir}:{base}")) })
    })
}

/// The args after the claude entrypoint: bypass-permissions (matching the user's
/// alias) + either start a fresh session (`--session-id`, for a new session) or
/// resume an existing one (`--resume`). Pure.
fn claude_args(session_id: &str, fresh: bool) -> Vec<String> {
    let flag = if fresh { "--session-id" } else { "--resume" };
    vec!["--dangerously-skip-permissions".into(), flag.into(), session_id.into()]
}

/// What the agent copy says where a Claude Code terminal would have started without a stand-in.
const NO_STAND_IN: &str =
    "The agent copy starts Claude Code only with CM_CLAUDE_BIN and a sandbox, or in the real-claude lane (scripts/agent-app.sh --real-claude)";

/// The program the agent copy's terminal runs in place of claude, when `CM_CLAUDE_BIN` names one: a proof
/// can then open the Terminal tab. Ignored outside the agent copy.
pub fn agent_stand_in(agent: bool, bin: Option<&str>) -> Option<String> {
    let bin = bin.map(str::trim).filter(|b| !b.is_empty())?;
    agent.then(|| bin.to_string())
}

/// What the copy may start as Claude Code: only `CM_CLAUDE_BIN`, only on a sandbox (`claude_sandbox()`). `Ok(None)`
/// outside the copy, where claude resolves as usual. Pure.
pub fn copy_claude_program(agent: bool, bin: Option<&str>, sandbox: Result<Option<PathBuf>, String>) -> Result<Option<String>, String> {
    match agent_stand_in(agent, bin) {
        Some(program) => match sandbox {
            Ok(Some(_)) => Ok(Some(program)),
            Ok(None) => Err(format!("The agent copy can't start {program}: it has no Claude sandbox")),
            Err(why) => Err(format!("The agent copy can't start {program}: {why}")),
        },
        None if agent => Err(NO_STAND_IN.into()),
        None => Ok(None),
    }
}

/// What a Claude Code terminal or chat host starts: in the agent copy its stand-in on a sandbox, else claude.
pub(crate) fn terminal_entry() -> Result<Entrypoint, String> {
    let bin = std::env::var("CM_CLAUDE_BIN").ok();
    match copy_claude_program(crate::agent_bridge::enabled(), bin.as_deref(), crate::agent_bridge::claude_sandbox())? {
        Some(program) => Ok(Entrypoint { program, path: None }),
        None => resolve_entrypoint(),
    }
}

/// What to run in a terminal: its argv, PATH and the environment it changes.
pub struct Launch {
    pub argv: Vec<String>,
    pub path: Option<String>,
    pub env: Vec<(String, String)>,
    pub env_remove: Vec<String>,
    /// The `--log-file` a fresh `agy` writes, which says which conversation it started.
    pub log_file: Option<PathBuf>,
}

/// Claude Code from `entry` with `args`, in the environment the user chose in Settings: what a terminal and a
/// chat host have in common.
pub fn claude_launch(entry: Entrypoint, args: Vec<String>) -> Launch {
    let mut argv = vec![entry.program];
    argv.extend(args);
    let mut env: Vec<(String, String)> =
        session_env(&crate::config::load()).into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    // The root the copy judged, resolved: what the child would make of the inherited value can differ.
    if let Ok(Some(root)) = crate::agent_bridge::claude_sandbox() {
        env.push(("CLAUDE_CONFIG_DIR".into(), root.to_string_lossy().into_owned()));
    }
    Launch { argv, path: entry.path, env, env_remove: Vec::new(), log_file: None }
}

/// A terminal's `claude --session-id` (fresh) or `--resume` for `session_id`.
pub fn terminal_launch(session_id: &str, fresh: bool) -> Result<Launch, String> {
    Ok(claude_launch(terminal_entry()?, claude_args(session_id, fresh)))
}

/// The user's real login PATH. A GUI app launched from Finder/Dock inherits
/// launchd's minimal PATH (`/usr/bin:/bin:/usr/sbin:/sbin`), which omits
/// `/opt/homebrew/bin` etc. — so the spawned `claude` (and the wrapper's
/// `yabai`/`jq`) isn't found, even though the same app launched from a terminal
/// works. Reconstruct PATH from a login shell once and apply it to spawned
/// terminals. `-l` sources the login profile (where Homebrew's `shellenv` lives)
/// but not the interactive rc, avoiding interactive-only hangs. Cached; `None`
/// (leave the inherited PATH alone) if capture fails or isn't a Unix shell.
pub(crate) fn login_path() -> Option<String> {
    static CACHE: OnceLock<Option<String>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
            // A \x01 sentinel brackets the value so any login-profile chatter on
            // stdout is ignored; printf's octal escape emits the raw byte.
            let out = std::process::Command::new(shell)
                .args(["-lc", r#"printf '\001%s\001' "$PATH""#])
                .output()
                .ok()?;
            let s = String::from_utf8_lossy(&out.stdout);
            let path = s.split('\u{1}').nth(1)?.to_string();
            (!path.is_empty()).then_some(path)
        })
        .clone()
}

/// The PATH an INTERACTIVE login shell sees — the one that includes whatever
/// `.zshrc`/`.bashrc` adds (nvm, fnm, asdf, Claude Code's native installer).
/// Only consulted when the login PATH has no match, because an interactive
/// rc can print prompts or block; a 3s deadline caps that. Cached.
fn interactive_path() -> Option<String> {
    static CACHE: OnceLock<Option<String>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
            let mut child = std::process::Command::new(shell)
                .args(["-ilc", r#"printf '\001%s\001' "$PATH""#])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .ok()?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if std::time::Instant::now() < deadline => {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                    // A hung interactive rc must not hang the app.
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return None;
                    }
                }
            }
            let out = child.wait_with_output().ok()?;
            let s = String::from_utf8_lossy(&out.stdout);
            let path = s.split('\u{1}').nth(1)?.to_string();
            (!path.is_empty()).then_some(path)
        })
        .clone()
}

/// Environment the user chose in Settings for every Claude Code session the app starts. Only adds: a variable
/// inherited from a terminal launch stays as it was when the setting is off.
pub(crate) fn session_env(cfg: &crate::config::Config) -> Vec<(&'static str, &'static str)> {
    let mut env = Vec::new();
    if cfg.sessions.even_more_dangerously_skip_permissions {
        env.push(("CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS", "1"));
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_args_resume_vs_fresh() {
        assert_eq!(
            claude_args("abc-123", false),
            vec!["--dangerously-skip-permissions", "--resume", "abc-123"]
        );
        assert_eq!(
            claude_args("abc-123", true),
            vec!["--dangerously-skip-permissions", "--session-id", "abc-123"]
        );
    }

    #[test]
    fn session_env_sets_skip_permissions_only_when_chosen() {
        let mut cfg = crate::config::Config::default();
        assert!(session_env(&cfg).is_empty());
        cfg.sessions.even_more_dangerously_skip_permissions = true;
        assert_eq!(session_env(&cfg), vec![("CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS", "1")]);
    }

    #[test]
    fn the_copy_starts_claude_code_only_with_a_stand_in_and_a_sandbox() {
        let root = || Ok(Some(PathBuf::from("/sandbox")));
        let refused = || Err("its sandbox root overlaps the real /Users/x/.claude".to_string());
        assert_eq!(copy_claude_program(false, None, refused()), Ok(None), "outside the copy: claude as usual");
        assert_eq!(copy_claude_program(false, Some("/bin/x"), refused()), Ok(None), "outside the copy CM_CLAUDE_BIN is ignored");
        assert_eq!(copy_claude_program(true, Some(" /bin/x "), root()), Ok(Some("/bin/x".into())));
        assert_eq!(copy_claude_program(true, None, root()), Err(NO_STAND_IN.to_string()));
        assert_eq!(copy_claude_program(true, Some("  "), root()), Err(NO_STAND_IN.to_string()));
        let err = copy_claude_program(true, Some("/bin/x"), refused()).unwrap_err();
        assert!(err.contains("/bin/x") && err.contains("overlaps the real"), "{err}");
        assert!(copy_claude_program(true, Some("/bin/x"), Ok(None)).is_err(), "a copy with no sandbox");
        assert_eq!(
            NO_STAND_IN,
            "The agent copy starts Claude Code only with CM_CLAUDE_BIN and a sandbox, or in the real-claude lane (scripts/agent-app.sh --real-claude)"
        );
    }

    /// Re-run as a child in the agent copy: the stand-in gets the sandbox root that was judged, resolved, so a
    /// relative or linked `CLAUDE_CONFIG_DIR` cannot resolve elsewhere from the session's cwd.
    #[test]
    fn the_copys_claude_runs_on_the_root_it_was_judged_by() {
        const CHILD: &str = "CCM_TEST_LAUNCH_CHILD";
        if std::env::var_os(CHILD).is_some() {
            match terminal_launch("abc", true) {
                Ok(launch) => println!("argv={:?} env={:?}", launch.argv, launch.env),
                Err(e) => println!("refused={e}"),
            }
            return;
        }
        let tmp = std::env::temp_dir().join(format!("ccm-launch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(tmp.join("sandbox")).unwrap();
        std::fs::create_dir_all(tmp.join("app")).unwrap();
        std::os::unix::fs::symlink(tmp.join("sandbox"), tmp.join("link")).unwrap();
        let run = |config_dir: &std::path::Path| {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "terminal::launch::tests::the_copys_claude_runs_on_the_root_it_was_judged_by", "--nocapture"])
                .env(CHILD, "1")
                .env("CM_AGENT", "1")
                .env("CM_CLAUDE_BIN", "/bin/echo")
                .env("CLAUDE_CONFIG_DIR", config_dir)
                .env("CLAUDE_CODE_MANAGER_CONFIG_DIR", tmp.join("app"))
                .current_dir(&tmp)
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout).into_owned()
        };
        let linked = run(&tmp.join("link"));
        let root = tmp.join("sandbox").canonicalize().unwrap();
        assert!(linked.contains("argv=[\"/bin/echo\""), "{linked}");
        assert!(linked.contains(&format!("(\"CLAUDE_CONFIG_DIR\", {:?})", root.display().to_string())), "{linked}");
        let relative = run(std::path::Path::new("sandbox"));
        assert!(relative.contains("refused=") && relative.contains("not an absolute path"), "{relative}");
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn a_terminal_launch_is_program_then_args() {
        // Skips where claude isn't installed at all (CI) — resolution is
        // covered by `which_in_*` below, which needs no real claude.
        if let Ok(launch) = terminal_launch("xyz", true) {
            let v = launch.argv;
            assert!(!v[0].is_empty(), "resolved a claude entrypoint");
            assert_eq!(&v[1..], &["--dangerously-skip-permissions", "--session-id", "xyz"]);
        }
    }

    #[test]
    fn which_in_finds_only_executables_in_order() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("cm-which-{}", std::process::id()));
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        // A non-executable file in the FIRST dir must be ignored, so the
        // executable in the second wins — a mode bit, not just a name match.
        std::fs::write(a.join("claude"), "not executable").unwrap();
        let real = b.join("claude");
        std::fs::write(&real, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();

        let path = format!("{}:{}", a.display(), b.display());
        assert_eq!(which_in(&path, "claude"), Some(real.clone()));
        assert_eq!(which_in(&path, "nope"), None);
        // Empty segments (a trailing colon) must not resolve to the cwd.
        assert_eq!(which_in(":", "claude"), None);

        std::fs::set_permissions(a.join("claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(which_in(&path, "claude"), Some(a.join("claude")), "first match wins");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn missing_claude_reports_where_it_looked() {
        // The message has to be actionable in the terminal pane: a bare
        // "No such file or directory (os error 2)" told a user nothing.
        let msg = super::resolve_entrypoint()
            .err()
            .unwrap_or_else(|| "couldn't find the `claude` executable. Looked ... in ~/.local/bin".into());
        assert!(msg.contains("claude"));
        assert!(msg.contains("~/.local/bin"), "names the directories it searched");
    }
}
