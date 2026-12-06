//! Which `claude` and `agy` a host runs, and the PATH it runs them with. A Dock launch inherits launchd's minimal PATH,
//! so the login shell's PATH is asked for once (`LoginPath`); the lookup is an explicit binary, else that PATH, else
//! the usual install folders.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use ccm_domain::Provider;

use crate::driver::{ChatDriver, DriverError, DriverFactory, DriverSpec, ProbeDone, Sink};
use crate::util::lock;
use crate::{agy, claude};

/// Where a CLI is looked for once the login PATH has none (`~` is the user's home).
pub const FALLBACK_DIRS: [&str; 3] = ["~/.local/bin", "/opt/homebrew/bin", "/usr/local/bin"];

/// The login shell's PATH, asked for at most once.
pub struct LoginPath {
    probe: Box<dyn Fn() -> Option<String> + Send + Sync>,
    found: OnceLock<Option<String>>,
}

impl LoginPath {
    /// Asks `$SHELL -lc` (the login profile, where Homebrew's shellenv lives) on first use; the app's choice.
    pub fn login_shell() -> LoginPath {
        LoginPath::probing(probe_login_shell)
    }

    /// Answers `path` and runs nothing: tests, and a caller that knows the PATH already.
    pub fn fixed(path: Option<String>) -> LoginPath {
        LoginPath::probing(move || path.clone())
    }

    /// Asks `probe` on first use.
    pub fn probing(probe: impl Fn() -> Option<String> + Send + Sync + 'static) -> LoginPath {
        LoginPath { probe: Box::new(probe), found: OnceLock::new() }
    }

    /// The PATH, probed on the first call.
    pub fn get(&self) -> Option<String> {
        self.found.get_or_init(|| (self.probe)()).clone()
    }
}

/// `$SHELL -lc 'printf "\001%s\001" "$PATH"'`: the sentinels skip whatever a login profile prints.
fn probe_login_shell() -> Option<String> {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".to_owned());
    let out = std::process::Command::new(shell)
        .args(["-lc", r#"printf '\001%s\001' "$PATH""#])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.split('\u{1}').nth(1).filter(|p| !p.is_empty()).map(str::to_owned)
}

/// A CLI to run and the PATH to give it (`None` keeps the inherited one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub program: PathBuf,
    pub path: Option<String>,
}

/// Finds `name`: `explicit` (with `~/` expanded) when set, which must be runnable; else the first runnable `name` on
/// `login_path`; else in `FALLBACK_DIRS`, whose folder then leads the PATH so what it shells out to resolves too.
pub fn find_program(
    name: &str,
    explicit: &str,
    home: Option<&Path>,
    login_path: Option<&str>,
    runnable: impl Fn(&Path) -> bool,
) -> Result<Found, String> {
    let explicit = explicit.trim();
    if !explicit.is_empty() {
        let program = expand_home(explicit, home);
        if !runnable(&program) {
            return Err(format!("{} is not an executable file. Fix it under Settings → Sessions.", program.display()));
        }
        return Ok(Found { program, path: login_path.map(str::to_owned) });
    }
    if let Some(path) = login_path
        && let Some(program) = path.split(':').filter(|d| !d.is_empty()).map(|d| Path::new(d).join(name)).find(|p| runnable(p))
    {
        return Ok(Found { program, path: Some(path.to_owned()) });
    }
    for dir in FALLBACK_DIRS.iter().map(|d| expand_home(d, home)) {
        let program = dir.join(name);
        if runnable(&program) {
            let base = login_path.unwrap_or("/usr/bin:/bin");
            return Ok(Found { program, path: Some(format!("{}:{base}", dir.display())) });
        }
    }
    Err(format!(
        "couldn't find the `{name}` executable: looked on your login-shell PATH and in {}. Add its folder to PATH in \
         ~/.zprofile, or set its path in Settings.",
        FALLBACK_DIRS.join(", ")
    ))
}

fn expand_home(path: &str, home: Option<&Path>) -> PathBuf {
    match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    }
}

/// A regular file someone may execute.
pub fn is_runnable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// What a Claude Code session puts in its children's environment to tie them to it (the session keys it leaves out of a
/// child's own configuration, the names its fresh-session launch deletes, an IDE terminal's port; claude 2.1.334). An
/// app started from inside a session would otherwise hand them to its CLI, which would then act as that session's child.
pub const SESSION_MARKERS: [&str; 21] = [
    "CLAUDECODE",
    "CLAUDE_CODE_BRIDGE_CHILD_HELD_TO_AUTO",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_CHILD_NOTES_DIR",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_CHROME_MCP_ORG_DENIED",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EVAL_INTERVIEW_SESSION",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_HOST_WORKTREE",
    "CLAUDE_CODE_HOST_WORKTREE_FENCE",
    "CLAUDE_CODE_INVOKED_SKILLS",
    "CLAUDE_CODE_LAUNCHED_BY_SESSION_IDS",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_SSE_PORT",
    "CLAUDE_CODE_STARTER_MAY_HOLD_CONNECTOR_FILE",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
];

/// The inherited variables a CLI must not see: the `SESSION_MARKERS` among them. Everything else (`ANTHROPIC_*`, the
/// user's `CLAUDE_CODE_*` settings, `CLAUDE_CONFIG_DIR`) reaches it, and a launch's own `env` is applied after.
pub fn scrubbed(inherited: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut names: Vec<String> = inherited.into_iter().filter(|k| SESSION_MARKERS.contains(&k.as_str())).collect();
    names.sort();
    names.dedup();
    names
}

/// What the lookup needs, some of it changed by Settings while the app runs.
pub(super) struct Programs {
    pub(super) claude: Option<PathBuf>,
    /// Settings → Sessions → Antigravity's binary path; empty looks agy up.
    pub(super) agy: Mutex<String>,
    /// agy's `HOME`, or why this copy may not start agy.
    pub(super) agy_home: Result<PathBuf, String>,
    pub(super) home: Option<PathBuf>,
    pub(super) login: Arc<LoginPath>,
}

impl Programs {
    /// `Event::AgyProgram`'s answer: the `agy` a start would run now, or why none would.
    pub(super) fn agy_program(&self) -> Result<String, String> {
        self.find(Provider::Agy).map(|found| found.program.display().to_string())
    }

    fn find(&self, provider: Provider) -> Result<Found, String> {
        let login = self.login.get();
        match provider {
            Provider::Claude => {
                let explicit = self.claude.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                find_program("claude", &explicit, self.home.as_deref(), login.as_deref(), is_runnable)
            }
            Provider::Agy => {
                self.agy_home.as_ref().map_err(Clone::clone)?;
                let explicit = lock(&self.agy).clone();
                find_program("agy", &explicit, self.home.as_deref(), login.as_deref(), is_runnable)
            }
        }
    }
}

/// Starts either CLI: finds its program now (so a Settings change applies to the next start), then hands the spec to
/// that provider's driver.
pub(super) struct RealFactory {
    pub(super) programs: Arc<Programs>,
    /// The backend's clock, which every driver stamps its events with.
    pub(super) clock: crate::hosts::Clock,
}

impl RealFactory {
    /// `spec` running the program a start would find now, on its `PATH`.
    fn resolve(&self, provider: Provider, spec: &mut DriverSpec) -> Result<(), DriverError> {
        let found = self.programs.find(provider).map_err(DriverError::Spawn)?;
        spec.program = found.program;
        spec.env.extend(found.path.map(|path| ("PATH".to_owned(), path)));
        Ok(())
    }
}

impl DriverFactory for RealFactory {
    fn start(&self, provider: Provider, mut spec: DriverSpec, sink: Sink) -> Result<Box<dyn ChatDriver>, DriverError> {
        self.resolve(provider, &mut spec)?;
        match provider {
            Provider::Claude => Ok(Box::new(claude::ClaudeDriver::start_on(spec, sink, Arc::clone(&self.clock))?)),
            Provider::Agy => Ok(Box::new(agy::AgyDriver::start_on(spec, sink, Arc::clone(&self.clock))?)),
        }
    }

    fn probe(&self, provider: Provider, mut spec: DriverSpec, done: ProbeDone) {
        if let Err(err) = self.resolve(provider, &mut spec) {
            return done(Err(err));
        }
        match provider {
            Provider::Claude => claude::ClaudeDriverFactory.probe(provider, spec, done),
            Provider::Agy => agy::AgyDriverFactory.probe(provider, spec, done),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(name: &str, explicit: &str, login: Option<&str>, present: &[&str]) -> Result<Found, String> {
        find_program(name, explicit, Some(Path::new("/home/u")), login, |p| present.iter().any(|q| Path::new(q) == p))
    }

    #[test]
    fn an_explicit_binary_wins_and_must_run() {
        let got = found("agy", "~/bin/agy", Some("/a:/b"), &["/home/u/bin/agy", "/a/agy"]);
        assert_eq!(got, Ok(Found { program: "/home/u/bin/agy".into(), path: Some("/a:/b".into()) }));
        assert!(found("agy", "/nope/agy", Some("/a"), &["/a/agy"]).is_err_and(|e| e.contains("/nope/agy is not an executable")));
    }

    #[test]
    fn the_login_path_comes_before_the_install_folders() {
        let got = found("claude", "", Some("/x::/y"), &["/y/claude", "/opt/homebrew/bin/claude"]);
        assert_eq!(got, Ok(Found { program: "/y/claude".into(), path: Some("/x::/y".into()) }));
        let got = found("claude", "", Some("/x"), &["/opt/homebrew/bin/claude", "/home/u/.local/bin/claude"]);
        assert_eq!(got, Ok(Found { program: "/home/u/.local/bin/claude".into(), path: Some("/home/u/.local/bin:/x".into()) }));
        let got = found("claude", "", None, &["/usr/local/bin/claude"]);
        assert_eq!(got, Ok(Found { program: "/usr/local/bin/claude".into(), path: Some("/usr/local/bin:/usr/bin:/bin".into()) }));
        assert!(found("claude", "", None, &[]).is_err_and(|e| e.contains("couldn't find the `claude` executable")));
    }

    #[test]
    fn only_inherited_claude_code_session_markers_are_scrubbed() {
        let markers = [
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDE_CODE_HOST_WORKTREE",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_CODE_SSE_PORT",
            "CLAUDE_PID",
        ];
        let config = [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_BASE_URL",
            "CLAUDE_CONFIG_DIR",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDE_CODE_USE_VERTEX",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "CLAUDE_CODE_MAX_OUTPUT_TOKENS",
            "CLAUDE_CODE_EVEN_MORE_DANGEROUSLY_SKIP_PERMISSIONS",
            "CLAUDE_CODE_SHELL",
            "CLAUDE_CODE_TMPDIR",
            "HOME",
        ];
        let inherited = markers.iter().chain(&config).chain(&markers).map(|k| (*k).to_owned());
        assert_eq!(scrubbed(inherited), markers, "markers once each, sorted; the user's configuration kept");
    }

    #[test]
    fn a_login_path_is_probed_once() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let login = LoginPath::probing(move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Some("/p".to_owned())
        });
        assert_eq!((login.get(), login.get()), (Some("/p".to_owned()), Some("/p".to_owned())));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
