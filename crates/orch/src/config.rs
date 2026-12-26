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
    /// The journal, live-hosting index and persistent machine identity.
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
    /// A desktop launch resolves provider exports inside the daemon, outside its command line.
    #[serde(default)]
    pub desktop: bool,
    /// An embedding process can supply the ccm helper when its own executable has no _shim command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shim_exe: Option<PathBuf>,
    /// True when the caller overrode runtime/state/session roots via env vars, so installed user services are skipped.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub custom_roots: bool,
    /// Diagnostic identity, independent of wire compatibility.
    pub build_id: String,
    pub timers: Timers,
}

/// The stores, launch homes, locks and journal that must agree even when callers share a socket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRoots {
    claude_root: PathBuf,
    claude_config_dir: PathBuf,
    agy_root: PathBuf,
    agy_home: Option<PathBuf>,
    codex_root: PathBuf,
    home: Option<PathBuf>,
    config_dir: PathBuf,
    state_dir: PathBuf,
}

/// Every wall-clock duration the daemon keeps, on its injected `Clock`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timers {
    /// Wire silence in a running turn before `wait` warns (`--quiet`'s default).
    pub quiet_ms: u64,
    /// How long an idle host stays warm before it is closed; its session resumes on the next `send`.
    pub idle_ttl_ms: u64,
    /// Retention of inactive session journals at startup.
    #[serde(default = "journal_ttl_ms")]
    pub journal_ttl_ms: u64,
    /// How long the daemon runs with no live host before it exits.
    pub daemon_idle_ms: u64,
    #[serde(default)]
    pub persist: bool,
    /// How long `stop` lets a CLI honour its interrupt before it ends the host.
    pub stop_grace_ms: u64,
    /// How long `spawn` waits for the CLI's handshake (agy lists its models from the network, about 4 s).
    pub handshake_ms: u64,
}

impl Default for Timers {
    fn default() -> Timers {
        Timers {
            quiet_ms: ms(Duration::from_secs(5 * 60)),
            idle_ttl_ms: ms(Duration::from_secs(30 * 60)),
            journal_ttl_ms: journal_ttl_ms(),
            daemon_idle_ms: ms(Duration::from_secs(60)),
            persist: false,
            stop_grace_ms: ms(Duration::from_secs(10)),
            handshake_ms: ms(Duration::from_secs(90)),
        }
    }
}

fn journal_ttl_ms() -> u64 {
    ms(Duration::from_secs(7 * 24 * 60 * 60))
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// The socket file inside the runtime dir.
const SOCKET: &str = "daemon.sock";

impl OrchConfig {
    /// Anchor relative roots before passing the config to a daemon that serves callers in other directories.
    pub fn from_env() -> Result<OrchConfig, String> {
        let var = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
        let home = var("HOME").map(absolute).transpose()?;
        let roots = ccm_core::real::EnvRoots::resolve(var, home.as_deref())?;
        let config_dir = absolute(ccm_core::persist::ConfigDir::from_process_env().path())?;
        let runtime_dir = absolute(runtime_dir(
            var,
            cfg!(target_os = "linux").then_some(Path::new("/run/user")),
            &std::env::temp_dir(),
        ))?;
        let state_dir = absolute(state_dir(var, &config_dir))?;
        let custom_roots = [
            "CCM_ORCH_RUNTIME_DIR",
            "CCM_ORCH_STATE_DIR",
            claude_code_manager_core::store::paths::CONFIG_DIR_VAR,
            "CLAUDE_CONFIG_DIR",
            "CCM_AGY_ROOT",
            "CCM_AGY_HOME",
            "CODEX_HOME",
        ]
        .into_iter()
        .any(|key| var(key).is_some());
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
            desktop: false,
            shim_exe: None,
            custom_roots,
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
            desktop: false,
            shim_exe: None,
            custom_roots: false,
            build_id: "test".to_owned(),
            timers: Timers::default(),
        }
    }

    pub(crate) fn session_roots(&self) -> SessionRoots {
        SessionRoots {
            claude_root: comparison_path(&self.claude_root),
            claude_config_dir: comparison_path(
                self.claude_config_dir
                    .as_deref()
                    .unwrap_or(&self.claude_root),
            ),
            agy_root: comparison_path(&self.agy_root),
            agy_home: self.agy_home.as_deref().ok().map(comparison_path),
            codex_root: comparison_path(&self.codex_root),
            home: self.home.as_deref().map(comparison_path),
            config_dir: comparison_path(&self.config_dir),
            state_dir: comparison_path(&self.state_dir),
        }
    }

    pub fn prepare_runtime(&self) -> Result<(), String> {
        self.check_socket()?;
        ccm_core::transport::local::prepare_runtime(&self.runtime_dir).map_err(|e| {
            format!(
                "unsafe or inaccessible CCM_ORCH_RUNTIME_DIR {}: {e}",
                self.runtime_dir.display()
            )
        })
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

// A store may not exist until its first session. Resolve aliases in the existing prefix only for the handshake.
fn comparison_path(path: &Path) -> PathBuf {
    for ancestor in path.ancestors() {
        if let Ok(mut resolved) = ancestor.canonicalize()
            && let Ok(tail) = path.strip_prefix(ancestor)
        {
            resolved.extend(tail.components());
            return resolved;
        }
    }
    path.to_path_buf()
}

fn absolute(path: impl AsRef<Path>) -> Result<PathBuf, String> {
    std::path::absolute(path.as_ref()).map_err(|e| {
        format!(
            "cannot resolve {} against the current directory: {e}",
            path.as_ref().display()
        )
    })
}

fn runtime_dir(
    var: impl Fn(&str) -> Option<String>,
    linux_users: Option<&Path>,
    temp: &Path,
) -> PathBuf {
    if let Some(path) = var("CCM_ORCH_RUNTIME_DIR") {
        return PathBuf::from(path);
    }
    let uid = ccm_core::transport::local::effective_uid();
    if let Some(users) = linux_users {
        let user = users.join(uid.to_string());
        let base = var("XDG_RUNTIME_DIR").map(PathBuf::from).or_else(|| {
            // A non-PAM SSH session can still share the user manager's private runtime.
            ccm_core::transport::local::verify_runtime(&user)
                .ok()
                .map(|()| user)
        });
        if let Some(dir) = base {
            return dir.join("claude-code-manager");
        }
    }
    temp.join(format!("ccm-{uid}"))
}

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

/// The identity stamp for `path` (version, file size, mtime), matching `build_id()`.
pub fn build_id_for(path: &Path) -> Option<String> {
    let version = env!("CARGO_PKG_VERSION");
    let m = std::fs::metadata(path).ok()?;
    let modified = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Some(format!("{version}-{:x}-{modified:x}", m.len()))
}

/// This binary's identity: its version, then its file's size and modification time, so a rebuilt or reinstalled `ccm`
/// reads as another build than the daemon an older one started.
pub fn build_id() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|path| build_id_for(&path))
        .unwrap_or_else(|| format!("{}-unknown", env!("CARGO_PKG_VERSION")))
}

/// Only comparable executable stamps authorize automatic replacement across installation paths.
pub fn is_newer_build(client_build: &str, daemon_build: &str) -> bool {
    fn stamp(build: &str) -> Option<u128> {
        let (prefix, time) = build.rsplit_once('-')?;
        let (version, size) = prefix.rsplit_once('-')?;
        if version.is_empty()
            || version.chars().any(char::is_whitespace)
            || !size
                .bytes()
                .chain(time.bytes())
                .all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        u64::from_str_radix(size, 16).ok()?;
        u128::from_str_radix(time, 16).ok()
    }
    stamp(client_build)
        .zip(stamp(daemon_build))
        .is_some_and(|(client, daemon)| client > daemon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_strictly_newer_valid_stamp_reloads() {
        let old = "1.2.3-ffff-f";
        let new = "1.2.3-beta-1-10";
        assert!(is_newer_build(new, old));
        assert!(!is_newer_build(old, new));
        assert!(!is_newer_build("9.9.9-1-0F", old));
        for bad in [
            "",
            "test",
            "1-unknown",
            "v-1",
            "-a-1",
            "v-xy-1",
            "v-1-+2",
            "v--3",
            "v-1-",
        ] {
            assert!(
                !is_newer_build(bad, old) && !is_newer_build(new, bad),
                "{bad}"
            );
        }
    }

    #[test]
    fn linux_runtime_uses_override_then_xdg_then_private_user_dir_then_temp() -> std::io::Result<()>
    {
        use ccm_core::transport::local::{effective_uid, prepare_runtime};
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = tempfile::tempdir()?;
        let users = root.path().join("run/user");
        let temp = root.path().join("tmp");
        let private = users.join(effective_uid().to_string());
        let fallback = temp.join(format!("ccm-{}", effective_uid()));
        let resolve = || runtime_dir(|_| None, Some(&users), &temp);
        assert_eq!(resolve(), fallback);
        assert!(
            !private.exists(),
            "discovery must never create /run/user entries"
        );
        prepare_runtime(&private)?;
        assert_eq!(resolve(), private.join("claude-code-manager"));
        let env = |k: &str| (k == "XDG_RUNTIME_DIR").then(|| "/xdg".into());
        assert_eq!(
            runtime_dir(env, Some(&users), &temp),
            Path::new("/xdg/claude-code-manager")
        );
        assert_eq!(
            runtime_dir(|k| Some(k.to_owned()), Some(&users), &temp),
            Path::new("CCM_ORCH_RUNTIME_DIR")
        );
        assert_eq!(runtime_dir(env, None, &temp), fallback);
        std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o755))?;
        assert_eq!(resolve(), fallback);
        std::fs::remove_dir(&private)?;
        let alias = root.path().join("alias");
        prepare_runtime(&alias)?;
        symlink(alias, &private)?;
        assert_eq!(resolve(), fallback);
        Ok(())
    }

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
                .env("HOME", "home")
                .env("CCM_ORCH_RUNTIME_DIR", sandbox.runtime_dir)
                .env("CLAUDE_CODE_MANAGER_CONFIG_DIR", "config")
                .env("CCM_ORCH_STATE_DIR", "state")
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
        assert_eq!(cfg.home, Some(cwd.join("home")));
        assert_eq!(cfg.config_dir, cwd.join("config"));
        assert_eq!(cfg.state_dir, cwd.join("state"));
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
