//! Everything a `RealBackend` reads, writes and runs, named explicitly: tests pass temp folders, and only the app's
//! startup (`RealConfig::from_env`) reads the process environment.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub use claude_code_manager_core::store::paths::agy_store;
use claude_code_manager_core::store::paths::{AgyOverrides, claude_root_from, codex_root_from};

use crate::hosts::{Clock, wall_clock};
use crate::opencode::Home;
use crate::persist::{ConfigDir, Opener, ZedOpener};
use crate::store::OpenCache;
use crate::timing;

use super::programs::LoginEnv;
use super::scratch::Scratch;
use super::zone::{OffsetAt, os_offset_at};

/// The roots, the Manager's own folders, the CLIs and the Zed opener of one backend.
pub struct RealConfig {
    pub shims: Option<crate::shim::ShimConfig>,
    /// The folder holding Claude's `projects/`: discovery reads it and a host resumes a session found in it.
    pub claude_root: PathBuf,
    /// `CLAUDE_CONFIG_DIR` for the CLI; `None` lets claude find its default (which is `claude_root`).
    pub claude_config_dir: Option<PathBuf>,
    /// The Antigravity CLI store discovery reads (`conversations/`, `brain/`).
    pub agy_root: PathBuf,
    /// The Codex CLI home discovery reads (`sessions/`, `archived_sessions/`, `session_index.jsonl`), and `CODEX_HOME`
    /// for every `codex` the app runs.
    pub codex_root: PathBuf,
    /// OpenCode's folders, for every `opencode` the app runs and the database discovery reads. `None` where that is kept
    /// in memory.
    pub opencode: Option<Home>,
    /// The `HOME` agy runs under (it reads and writes `<home>/.gemini/antigravity-cli`), or why this copy must not
    /// start agy.
    pub agy_home: Result<PathBuf, String>,
    /// `config.json`, `session-meta.json`, `returned.json` and the status file.
    pub config_dir: ConfigDir,
    /// Discovery's cache folder; `None` keeps it in memory.
    pub cache_dir: Option<PathBuf>,
    /// Optional shared cache of rendered transcripts, keyed by file stamp; `None` in production.
    pub open_cache: Option<Arc<OpenCache>>,
    /// A `claude` to run; `None` looks it up. The others' come from Settings (`sessions.*.binaryPath`).
    pub claude_binary: Option<PathBuf>,
    /// The user's home: `~/` in a binary path and in the folders searched after the PATH.
    pub home: Option<PathBuf>,
    /// The login shell's environment: the PATH a CLI is looked up on and runs with, and the variables it adds.
    pub login_env: Arc<LoginEnv>,
    pub opener: Arc<dyn Opener>,
    /// A dev build publishes `session-status.dev.json`, so it never fights the installed app over one file.
    pub dev_build: bool,
    /// The UTC offset in effect at a local minute, for global find's `before:`/`after:` dates.
    pub local_offset: OffsetAt,
    /// Epoch milliseconds for every stamp the backend makes (activity, unread, parked, exits, composer edits).
    pub clock: Clock,
    /// How often the poller re-discovers unprompted; `None` runs it only when woken, and a test calls `poll_now`.
    pub poll_interval: Option<Duration>,
    /// A live test run's (`ccm-app --live`): the backend writes the `ccm-live:` stderr lines its harness follows
    /// (`live_log`) and starts a host only in a working folder this accepts.
    pub live: Option<Scratch>,
}

/// The roots and agy's home the environment names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvRoots {
    pub claude_root: PathBuf,
    pub claude_config_dir: Option<PathBuf>,
    pub agy_root: PathBuf,
    pub agy_home: Result<PathBuf, String>,
    pub codex_root: PathBuf,
    pub opencode: Option<Home>,
}

/// Why a copy with its own Agy store refuses to start agy without a home of its own.
pub const AGY_HOME_REFUSAL: &str = "This copy of the app keeps its sessions apart from your own, and agy always writes \
                                    to ~/.gemini/antigravity-cli. Set CCM_AGY_HOME to a separate home to run agy here.";

impl EnvRoots {
    /// Agy always writes under its process HOME. An explicit store needs a separate home to keep launches out of the user's store.
    pub fn resolve(var: impl Fn(&str) -> Option<String>, home: Option<&Path>) -> Result<EnvRoots, String> {
        let var = |key: &str| var(key).map(Into::into);
        let error = |e| format!("cannot resolve session roots against the current directory: {e}");
        let agy = AgyOverrides::from_env(var).map_err(error)?;
        let (home_dir, agy_root) = home.zip(agy.store(home)).ok_or("no home folder (HOME is unset) to find ~/.claude and ~/.gemini in")?;
        let claude_config_dir = claude_root_from(var("CLAUDE_CONFIG_DIR"), None).map_err(error)?;
        let claude_root = claude_config_dir.clone().unwrap_or_else(|| home_dir.join(".claude"));
        let own_home = agy.home.filter(|h| !same_dir(h, home_dir));
        let agy_home = match (own_home, agy.root) {
            (Some(h), _) => Ok(h),
            (None, Some(_)) => Err(AGY_HOME_REFUSAL.to_owned()),
            (None, None) => Ok(home_dir.to_path_buf()),
        };
        let codex_root = codex_root_from(var("CODEX_HOME"), None).map_err(error)?.unwrap_or_else(|| home_dir.join(".codex"));
        let opencode = Home::from_vars(var, home).map_err(error)?;
        Ok(EnvRoots { claude_root, claude_config_dir, agy_root, agy_home, codex_root, opencode })
    }
}

/// Whether two paths name one folder, symlinks resolved.
fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

impl RealConfig {
    /// Whether agy runs under a home other than the user's own (a sandbox without a macOS login keychain).
    pub(super) fn agy_sandboxed(&self) -> bool {
        matches!(&self.agy_home, Ok(agy) if self.home.as_deref().is_none_or(|user| !same_dir(agy, user)))
    }

    pub fn device_cache_dir() -> Option<PathBuf> {
        claude_code_manager_core::store::paths::default_cache_dir()
    }

    /// The app's backend: the roots the environment names, the config dir `ConfigDir::from_process_env` finds, ccm's
    /// own discovery cache, CLIs looked up on and given the login shell's environment, and the real Zed.
    pub fn from_env() -> Result<RealConfig, String> {
        let var = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
        let home = var("HOME").map(PathBuf::from);
        let roots = EnvRoots::resolve(var, home.as_deref())?;
        let login_env = Arc::new(LoginEnv::login_shell());
        let opener = Arc::new(LoginZed { home: home.clone(), login: Arc::clone(&login_env) });
        Ok(RealConfig {
            claude_root: roots.claude_root,
            claude_config_dir: roots.claude_config_dir,
            agy_root: roots.agy_root,
            agy_home: roots.agy_home,
            codex_root: roots.codex_root,
            opencode: roots.opencode,
            config_dir: ConfigDir::from_process_env(),
            cache_dir: Self::device_cache_dir(),
            open_cache: None,
            claude_binary: None,
            home,
            login_env,
            opener,
            dev_build: cfg!(debug_assertions),
            local_offset: os_offset_at(),
            clock: wall_clock(),
            poll_interval: Some(timing::DISCOVERY_POLL),
            shims: None,
            live: None,
        })
    }
}

impl RealConfig {
    /// A config for a client with no windows (the `ccm session` daemon), which only hosts CLIs: `roots` and
    /// `config_dir` as given, CLIs looked up on `login_env`, no discovery cache or poller, no Zed and no status file.
    pub fn headless(roots: EnvRoots, config_dir: ConfigDir, home: Option<PathBuf>, login_env: Arc<LoginEnv>, clock: Clock) -> RealConfig {
        RealConfig {
            claude_root: roots.claude_root,
            claude_config_dir: roots.claude_config_dir,
            agy_root: roots.agy_root,
            agy_home: roots.agy_home,
            codex_root: roots.codex_root,
            opencode: roots.opencode,
            config_dir,
            cache_dir: None,
            open_cache: None,
            claude_binary: None,
            home,
            login_env,
            opener: Arc::new(NoZed),
            dev_build: false,
            local_offset: Arc::new(|_| 0),
            clock,
            poll_interval: None,
            shims: None,
            live: None,
        }
    }
}

/// A headless client's opener: it has no folder to show.
struct NoZed;

impl Opener for NoZed {
    fn open_zed(&self, target: &str) -> Result<(), String> {
        Err(format!("{target} cannot be opened in Zed from here"))
    }
}

/// The real Zed, found on the login PATH asked for when a folder is first opened.
struct LoginZed {
    home: Option<PathBuf>,
    login: Arc<LoginEnv>,
}

impl Opener for LoginZed {
    fn open_zed(&self, target: &str) -> Result<(), String> {
        ZedOpener::new(self.home.clone(), self.login.path()).open_zed(target)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn roots(vars: &[(&str, &str)]) -> EnvRoots {
        let vars: HashMap<String, String> = vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        EnvRoots::resolve(|k| vars.get(k).cloned(), Some(Path::new("/nohome/u"))).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn the_defaults_are_the_users_own_folders() {
        let got = roots(&[]);
        assert_eq!(got.claude_root, Path::new("/nohome/u/.claude"));
        assert_eq!(got.claude_config_dir, None);
        assert_eq!(got.agy_root, Path::new("/nohome/u/.gemini/antigravity-cli"));
        assert_eq!(got.agy_home, Ok(PathBuf::from("/nohome/u")));
        assert_eq!(got.codex_root, Path::new("/nohome/u/.codex"));
        assert_eq!(got.opencode.unwrap().db, Path::new("/nohome/u/.local/share/opencode/opencode.db"));
    }

    #[test]
    fn opencodes_variables_move_the_folders_discovery_reads_and_its_cli_runs_on() {
        let got = roots(&[("OPENCODE_DB", "/sb/my.db"), ("XDG_STATE_HOME", "/sb/state")]).opencode.unwrap();
        assert_eq!((got.db.as_path(), got.state.as_path()), (Path::new("/sb/my.db"), Path::new("/sb/state/opencode")));
        assert_eq!(roots(&[("OPENCODE_DB", ":memory:")]).opencode, None, "the other CLIs' roots still resolve");
    }

    #[test]
    fn relative_env_roots_anchor_discovery_and_launches_to_the_caller() -> Result<(), Box<dyn std::error::Error>> {
        let cwd = std::env::current_dir()?;
        let got = roots(&[("CLAUDE_CONFIG_DIR", "claude"), ("CCM_AGY_HOME", "sandbox"), ("CODEX_HOME", "codex")]);
        assert_eq!(got.claude_root, cwd.join("claude"));
        assert_eq!(got.claude_config_dir, Some(got.claude_root));
        assert_eq!(got.codex_root, cwd.join("codex"));
        assert_eq!(got.agy_home, Ok(cwd.join("sandbox")));
        assert_eq!(got.agy_root, agy_store(&cwd.join("sandbox")));
        let guarded = EnvRoots::resolve(
            |key| match key {
                "CCM_AGY_ROOT" => Some("store".into()),
                "CCM_AGY_HOME" => Some(".".into()),
                _ => None,
            },
            Some(&cwd),
        )?;
        assert_eq!(guarded.agy_root, cwd.join("store"));
        assert_eq!(guarded.agy_home, Err(AGY_HOME_REFUSAL.to_owned()));
        Ok(())
    }

    #[test]
    fn codex_home_moves_the_codex_store_discovery_reads() {
        assert_eq!(roots(&[("CODEX_HOME", "/sb/codex")]).codex_root, Path::new("/sb/codex"));
    }

    #[test]
    fn a_sandboxed_agy_store_needs_a_home_of_its_own() {
        let got = roots(&[("CLAUDE_CONFIG_DIR", "/sb/claude"), ("CCM_AGY_ROOT", "/sb/agy")]);
        assert_eq!((got.claude_root.as_path(), got.claude_config_dir.as_deref()), (Path::new("/sb/claude"), Some(Path::new("/sb/claude"))));
        assert_eq!(got.agy_root, Path::new("/sb/agy"));
        assert_eq!(got.agy_home, Err(AGY_HOME_REFUSAL.to_owned()));
        let own = roots(&[("CCM_AGY_ROOT", "/sb/agy"), ("CCM_AGY_HOME", "/sb/home")]);
        assert_eq!((own.agy_root.as_path(), own.agy_home), (Path::new("/sb/agy"), Ok(PathBuf::from("/sb/home"))));
        let same = roots(&[("CCM_AGY_ROOT", "/sb/agy"), ("CCM_AGY_HOME", "/nohome/u")]);
        assert!(same.agy_home.is_err(), "the user's own home is no sandbox");
    }

    #[test]
    fn daemon_and_reader_agree_on_agys_store() -> Result<(), Box<dyn std::error::Error>> {
        let cwd = std::env::current_dir()?;
        let home = Path::new("/nohome/u");
        for root in [None, Some(""), Some(" "), Some("/sb/root")] {
            for agy_home in [None, Some(""), Some(" "), Some("/sb/home")] {
                let var = |key: &str| match key {
                    "CCM_AGY_ROOT" => root,
                    "CCM_AGY_HOME" => agy_home,
                    _ => None,
                };
                let expected = match (root, agy_home) {
                    (Some(" "), _) => " ",
                    (Some("/sb/root"), _) => "/sb/root",
                    (_, Some(" ")) => " /.gemini/antigravity-cli",
                    (_, Some("/sb/home")) => "/sb/home/.gemini/antigravity-cli",
                    _ => "/nohome/u/.gemini/antigravity-cli",
                };
                let daemon = EnvRoots::resolve(|key| var(key).map(str::to_owned), Some(home))?;
                let reader = AgyOverrides::from_env(|key| var(key).map(Into::into))?.store(Some(home));
                assert_eq!(reader, Some(cwd.join(expected)), "root={root:?}, home={agy_home:?}");
                assert_eq!(Some(daemon.agy_root), reader, "root={root:?}, home={agy_home:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn agys_own_home_alone_moves_the_store_discovery_reads() {
        let got = roots(&[("CCM_AGY_HOME", "/sb/home")]);
        assert_eq!((got.agy_root.as_path(), got.agy_home), (Path::new("/sb/home/.gemini/antigravity-cli"), Ok(PathBuf::from("/sb/home"))));
    }

    #[test]
    fn no_home_is_an_error() {
        assert!(EnvRoots::resolve(|_| None, None).is_err());
    }
}
