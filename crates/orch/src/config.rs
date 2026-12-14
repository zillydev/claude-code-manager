//! Everything the daemon and its clients read, write and run, named explicitly: tests build one in a temp folder
//! (`OrchConfig::in_dir`), and only `OrchConfig::from_env` (checks.toml's orch-runtime-dir rule) reads the process
//! environment, so no test ever reaches the user's live daemon, its sessions or the app's session locks.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The daemon's socket, state and timers, and where the CLIs it hosts keep their sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchConfig {
    /// Holds the daemon's socket (`daemon.sock`): per user, never shared with another user's daemon.
    pub runtime_dir: PathBuf,
    /// The journal, the live-hosting index and the daemon's own prompt stores.
    pub state_dir: PathBuf,
    /// The Manager's config dir: `config.json`'s `sessions` settings and the session locks the app shares.
    pub config_dir: PathBuf,
    pub claude_root: PathBuf,
    /// `CLAUDE_CONFIG_DIR` for the CLI, when it is not Claude's default.
    pub claude_config_dir: Option<PathBuf>,
    pub agy_root: PathBuf,
    /// The `HOME` agy runs under, or why it may not run here.
    pub agy_home: Result<PathBuf, String>,
    pub codex_root: PathBuf,
    pub home: Option<PathBuf>,
    /// The PATH each CLI is looked up on and runs with.
    pub path: Option<String>,
    /// What a client and its daemon compare: a daemon of another build replaces itself (`protocol::Hello`).
    pub build_id: String,
    pub timers: Timers,
}

/// Every wall-clock duration the daemon keeps, on its injected `Clock`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timers {
    /// Wire silence in a running turn before `wait` warns (`--quiet`'s default).
    pub quiet_ms: u64,
    /// How long an idle host stays warm before it is closed; its session resumes on the next `send`.
    pub idle_ttl_ms: u64,
    /// How long the daemon runs with no live host before it exits.
    pub daemon_idle_ms: u64,
    /// How long `stop` lets a CLI honour its interrupt before it ends the host.
    pub stop_grace_ms: u64,
    /// How long `spawn` waits for the CLI's handshake (agy lists its models from the network, about 4 s).
    pub handshake_ms: u64,
}

impl Default for Timers {
    fn default() -> Timers {
        Timers {
            quiet_ms: ms(Duration::from_secs(5 * 60)),
            idle_ttl_ms: ms(Duration::from_secs(10 * 60)),
            daemon_idle_ms: ms(Duration::from_secs(60)),
            stop_grace_ms: ms(Duration::from_secs(10)),
            handshake_ms: ms(Duration::from_secs(90)),
        }
    }
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// The socket file inside the runtime dir.
const SOCKET: &str = "daemon.sock";

impl OrchConfig {
    /// The user's own: the runtime dir `$CCM_ORCH_RUNTIME_DIR`, else a per-user folder in the temp dir; the Manager's
    /// config dir as the app resolves it; the state dir as `state_dir` resolves it; the CLI roots as the app resolves
    /// them; the PATH this process runs with.
    pub fn from_env() -> Result<OrchConfig, String> {
        let var = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
        let home = var("HOME").map(PathBuf::from);
        let roots = ccm_core::real::EnvRoots::resolve(var, home.as_deref())?;
        let config_dir = ccm_core::persist::ConfigDir::from_process_env()
            .path()
            .to_path_buf();
        // SAFETY: getuid(2) takes no arguments and cannot fail.
        let uid = unsafe { libc::getuid() };
        let runtime_dir = var("CCM_ORCH_RUNTIME_DIR").map_or_else(
            || std::env::temp_dir().join(format!("ccm-{uid}")),
            PathBuf::from,
        );
        let state_dir = state_dir(var, &config_dir);
        Ok(OrchConfig {
            runtime_dir,
            state_dir,
            config_dir,
            claude_root: roots.claude_root,
            claude_config_dir: roots.claude_config_dir,
            agy_root: roots.agy_root,
            agy_home: roots.agy_home,
            codex_root: roots.codex_root,
            home,
            path: var("PATH"),
            build_id: build_id(),
            timers: Timers::default(),
        })
    }

    /// Everything inside `dir` (a test's temp folder): its own socket, state, config, CLI roots and home, no PATH.
    pub fn in_dir(dir: &Path) -> OrchConfig {
        OrchConfig {
            runtime_dir: dir.join("run"),
            state_dir: dir.join("state"),
            config_dir: dir.join("config"),
            claude_root: dir.join("claude"),
            claude_config_dir: Some(dir.join("claude")),
            agy_root: dir.join("home/.gemini/antigravity-cli"),
            agy_home: Ok(dir.join("home")),
            codex_root: dir.join("codex"),
            home: Some(dir.join("home")),
            path: None,
            build_id: "test".to_owned(),
            timers: Timers::default(),
        }
    }

    pub fn socket(&self) -> PathBuf {
        self.runtime_dir.join(SOCKET)
    }

    /// The socket's path fits a Unix socket address (`sun_path`, 104 bytes on macOS with its NUL); a longer runtime dir
    /// is refused with how to fix it, never left to the OS's bare "path must be shorter than SUN_LEN".
    pub fn check_socket(&self) -> Result<(), String> {
        let len = self.socket().as_os_str().len();
        if len < SOCKET_PATH_MAX {
            return Ok(());
        }
        Err(format!(
            "the daemon's socket {} is {len} bytes, and a Unix socket's path must be under {SOCKET_PATH_MAX}: set \
             CCM_ORCH_RUNTIME_DIR to a shorter folder",
            self.socket().display()
        ))
    }
}

/// `sizeof(sockaddr_un.sun_path)` on macOS (Linux allows 108): a socket path must be shorter, its NUL included.
pub const SOCKET_PATH_MAX: usize = 104;

/// The journal's folder: `$CCM_ORCH_STATE_DIR`; else, beside a runtime dir `$CCM_ORCH_RUNTIME_DIR` moved, its own
/// `<runtime>/state`, so a daemon run apart from the user's (a test, a second instance) never shares or rewrites the
/// user's journal; else `<config>/orch`. `var` answers only non-empty values.
fn state_dir(var: impl Fn(&str) -> Option<String>, config_dir: &Path) -> PathBuf {
    match (var("CCM_ORCH_STATE_DIR"), var("CCM_ORCH_RUNTIME_DIR")) {
        (Some(state), _) => PathBuf::from(state),
        (None, Some(runtime)) => PathBuf::from(runtime).join("state"),
        (None, None) => config_dir.join("orch"),
    }
}

/// This binary's identity: its version, then its file's size and modification time, so a rebuilt or reinstalled `ccm`
/// reads as another build than the daemon an older one started.
pub fn build_id() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let stamp = std::env::current_exe()
        .and_then(std::fs::metadata)
        .ok()
        .map(|m| {
            let modified = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            format!("{:x}-{modified:x}", m.len())
        });
    format!(
        "{version}-{}",
        stamp.unwrap_or_else(|| "unknown".to_owned())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_env_roots_in_daemon_config() -> Result<(), Box<dyn std::error::Error>> {
        // Give from_env its own cwd and environment without changing either for parallel tests.
        const CHILD: &str = "CCM_TEST_ROOTS_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let dir = tempfile::tempdir()?;
            let sandbox = OrchConfig::in_dir(dir.path());
            let output = std::process::Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    std::thread::current().name().ok_or("unnamed test")?,
                ])
                .current_dir(dir.path())
                .env_clear()
                .env(CHILD, "1")
                .env("HOME", dir.path().join("home"))
                .env("CCM_ORCH_RUNTIME_DIR", sandbox.runtime_dir)
                .env("CLAUDE_CODE_MANAGER_CONFIG_DIR", sandbox.config_dir)
                .env("CLAUDE_CONFIG_DIR", "claude")
                .env("CODEX_HOME", "codex")
                .env("CCM_AGY_ROOT", "store")
                .env("CCM_AGY_HOME", "sandbox")
                .output()?;
            assert!(output.status.success(), "{output:?}");
            return Ok(());
        }

        let cwd = std::env::current_dir()?;
        let cfg = OrchConfig::from_env()?;
        assert_eq!(cfg.claude_root, cwd.join("claude"));
        assert_eq!(cfg.claude_config_dir.as_ref(), Some(&cfg.claude_root));
        assert_eq!(cfg.codex_root, cwd.join("codex"));
        assert_eq!(cfg.agy_home, Ok(cwd.join("sandbox")));
        assert_eq!(cfg.agy_root, cwd.join("store"));

        let reader = claude_code_manager_core::store::paths::Roots::from_env()?;
        assert_eq!(reader.claude, Some(cfg.claude_root));
        assert_eq!(reader.agy, Some(cfg.agy_root));
        assert_eq!(reader.codex, Some(cfg.codex_root));
        Ok(())
    }

    #[test]
    fn a_moved_runtime_dir_takes_its_state_with_it_unless_the_state_dir_is_named() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                vars.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        let config = Path::new("/home/u/.config/claude-code-manager");
        assert_eq!(state_dir(env(&[]), config), config.join("orch"));
        assert_eq!(
            state_dir(env(&[("CCM_ORCH_RUNTIME_DIR", "/tmp/run")]), config),
            Path::new("/tmp/run/state")
        );
        const BOTH: [(&str, &str); 2] = [
            ("CCM_ORCH_RUNTIME_DIR", "/tmp/run"),
            ("CCM_ORCH_STATE_DIR", "/tmp/state"),
        ];
        assert_eq!(state_dir(env(&BOTH), config), Path::new("/tmp/state"));
        assert_eq!(
            state_dir(env(&[("CCM_ORCH_STATE_DIR", "/tmp/state")]), config),
            Path::new("/tmp/state")
        );
    }

    #[test]
    fn a_runtime_dir_too_long_for_a_socket_is_refused_with_the_fix() {
        let fits = OrchConfig::in_dir(Path::new("/tmp/o"));
        assert_eq!(fits.check_socket(), Ok(()));
        let long = OrchConfig::in_dir(&Path::new("/tmp").join("x".repeat(SOCKET_PATH_MAX)));
        assert!(
            long.check_socket()
                .is_err_and(|e| e.contains("CCM_ORCH_RUNTIME_DIR"))
        );
    }
}
