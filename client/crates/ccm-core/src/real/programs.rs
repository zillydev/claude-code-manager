//! Which `claude`, `agy` and `codex` a host runs, and the environment it runs them with. A Dock launch inherits launchd's
//! minimal environment, so the login shell's is asked for once (`LoginEnv`): its PATH finds the CLIs, and the variables
//! the app's own environment lacks (a profile's `AGY_CLI_*` or `ANTHROPIC_*` settings) reach them too, each provider's
//! only its own and never a store root the app resolved itself. The lookup is an explicit binary, else that PATH, else
//! the usual install folders.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use ccm_domain::backend::TitleFailure;
use ccm_domain::{Event, Provider};

use crate::driver::{ChatDriver, DriverError, DriverFactory, DriverSpec, NativeCall, NativeDone, ProbeDone, Sink, TitleDone};
use crate::util::lock;
use crate::{agy, claude, codex};

use super::config::RealConfig;

/// Where a CLI is looked for once the login PATH has none (`~` is the user's home).
pub const FALLBACK_DIRS: [&str; 3] = ["~/.local/bin", "/opt/homebrew/bin", "/usr/local/bin"];

/// What the shell keeps about itself rather than the user's settings: never handed on from the probe.
const SHELL_STATE: [&str; 4] = ["_", "OLDPWD", "PWD", "SHLVL"];

type StoreRoot = (&'static str, fn(&RealConfig) -> Option<&Path>);

/// Where the CLIs keep their sessions, which the app resolved for itself (`RealConfig`'s roots): a login export of
/// another would have a Dock-launched CLI write sessions outside the folders the app watches.
pub(super) const STORE_ROOTS: [StoreRoot; 4] = [
    ("CLAUDE_CONFIG_DIR", |cfg| cfg.claude_config_dir.as_deref()),
    ("CCM_AGY_ROOT", |cfg| Some(&cfg.agy_root)),
    ("CCM_AGY_HOME", |cfg| cfg.agy_home.as_deref().ok().or(cfg.home.as_deref())),
    ("CODEX_HOME", |cfg| Some(&cfg.codex_root)),
];

/// The prefixes of the other provider's settings and credentials: a login export of one CLI's key never reaches the other.
fn foreign_prefixes(provider: Provider) -> &'static [&'static str] {
    match provider {
        Provider::Claude => &["AGY_", "GEMINI_", "ANTIGRAVITY_"],
        Provider::Agy => &["ANTHROPIC_", "CLAUDE"],
        Provider::Codex => &["ANTHROPIC_", "CLAUDE", "AGY_", "GEMINI_", "ANTIGRAVITY_"],
    }
}

/// Environment variables, name then value.
pub type Vars = Vec<(String, String)>;

/// The login shell's environment, asked for at most once.
pub struct LoginEnv {
    probe: Box<dyn Fn() -> Option<Vars> + Send + Sync>,
    found: OnceLock<Vars>,
}

impl LoginEnv {
    /// Asks `$SHELL -lc` (the login profile, where Homebrew's shellenv and the user's exports live) on first use; the
    /// app's choice.
    pub fn login_shell() -> LoginEnv {
        LoginEnv::probing(probe_login_shell)
    }

    /// A login environment of only `path` (none when `None`), running nothing: tests, and a caller that knows the PATH.
    pub fn with_path(path: Option<String>) -> LoginEnv {
        LoginEnv::fixed(path.map(|p| ("PATH".to_owned(), p)).into_iter().collect())
    }

    /// Answers `vars` and runs nothing.
    pub fn fixed(vars: Vars) -> LoginEnv {
        LoginEnv::probing(move || Some(vars.clone()))
    }

    /// Asks `probe` on first use; `None` is a probe that failed, which reads as an empty environment.
    pub fn probing(probe: impl Fn() -> Option<Vars> + Send + Sync + 'static) -> LoginEnv {
        LoginEnv { probe: Box::new(probe), found: OnceLock::new() }
    }

    /// Every variable, probed on the first call.
    pub fn vars(&self) -> &[(String, String)] {
        self.found.get_or_init(|| (self.probe)().unwrap_or_default())
    }

    /// The PATH, probed on the first call.
    pub fn path(&self) -> Option<String> {
        self.vars().iter().find(|(k, _)| k == "PATH").map(|(_, v)| v.clone()).filter(|p| !p.is_empty())
    }
}

/// `$SHELL -lc` printing `env -0` between sentinels, which skip whatever a login profile prints.
fn probe_login_shell() -> Option<Vars> {
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".to_owned());
    let out = std::process::Command::new(shell)
        .args(["-lc", r#"printf '\001'; /usr/bin/env -0; printf '\001'"#])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    parse_env(&String::from_utf8_lossy(&out.stdout))
}

/// The variables between the probe's sentinels, `NAME=value` each ended by a NUL.
fn parse_env(printed: &str) -> Option<Vars> {
    let body = printed.split('\u{1}').nth(1)?;
    let vars: Vars = body
        .split('\0')
        .filter_map(|entry| entry.split_once('='))
        .filter(|(k, _)| !k.is_empty())
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    (!vars.is_empty()).then_some(vars)
}

/// The login variables `provider`'s CLI gets on top of the app's own environment: those `inherited` lacks, but for the
/// PATH (which `find_program` chooses), the shell's own state, a Claude Code session's markers, the store roots the app
/// resolved, the other provider's settings and credentials, and the names in `own`, which the launch sets itself.
pub fn login_extras(login: &[(String, String)], provider: Provider, inherited: impl Fn(&str) -> bool, own: &[&str]) -> Vars {
    let foreign = foreign_prefixes(provider);
    login
        .iter()
        .filter(|(k, _)| k != "PATH" && !SHELL_STATE.contains(&k.as_str()) && !SESSION_MARKERS.contains(&k.as_str()))
        .filter(|(k, _)| !STORE_ROOTS.iter().any(|(key, _)| k == key) && !foreign.iter().any(|p| k.starts_with(p)))
        .filter(|(k, _)| !own.contains(&k.as_str()) && !inherited(k))
        .cloned()
        .collect()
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
    /// Settings → Sessions → Codex's binary path; empty looks codex up.
    pub(super) codex: Mutex<String>,
    /// agy's `HOME`, or why this copy may not start agy.
    pub(super) agy_home: Result<PathBuf, String>,
    pub(super) home: Option<PathBuf>,
    pub(super) login: Arc<LoginEnv>,
}

impl Programs {
    /// `Event::Program` for each provider whose binary Settings names: what a start would run now, or why none would.
    pub(super) fn found(&self) -> [Event; 2] {
        [Provider::Agy, Provider::Codex]
            .map(|provider| Event::Program { provider, found: self.find(provider).map(|found| found.program.display().to_string()) })
    }

    fn find(&self, provider: Provider) -> Result<Found, String> {
        let login = self.login.path();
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
            Provider::Codex => {
                let explicit = lock(&self.codex).clone();
                find_program("codex", &explicit, self.home.as_deref(), login.as_deref(), is_runnable)
            }
        }
    }
}

/// Starts any provider's CLI: finds its program now (so a Settings change applies to the next start), then hands the spec to
/// that provider's driver.
pub(super) struct RealFactory {
    pub(super) programs: Arc<Programs>,
    /// The backend's clock, which every driver stamps its events with.
    pub(super) clock: crate::hosts::Clock,
}

impl RealFactory {
    /// `spec` running the program a start would find now, on its `PATH`, with the login variables the app lacks first
    /// so the launch's own `env` still wins.
    fn resolve(&self, provider: Provider, spec: &mut DriverSpec) -> Result<(), DriverError> {
        let found = self.programs.find(provider).map_err(DriverError::Spawn)?;
        spec.program = found.program;
        self.with_login(provider, spec);
        spec.env.extend(found.path.map(|path| ("PATH".to_owned(), path)));
        Ok(())
    }

    /// `spec`'s environment led by the login variables `provider`'s CLI gets (`login_extras`).
    fn with_login(&self, provider: Provider, spec: &mut DriverSpec) {
        let own: Vec<&str> = spec.env.iter().map(|(k, _)| k.as_str()).chain(claude::ENV.iter().map(|(k, _)| *k)).collect();
        let extras = login_extras(self.programs.login.vars(), provider, |k| std::env::var_os(k).is_some(), &own);
        spec.env.splice(0..0, extras);
    }
}

impl DriverFactory for RealFactory {
    fn start(&self, provider: Provider, mut spec: DriverSpec, sink: Sink) -> Result<Box<dyn ChatDriver>, DriverError> {
        self.resolve(provider, &mut spec)?;
        // The Claude a Codex host asks titles of is found as a Claude host is; with none, the session goes untitled.
        let asker = spec.title.as_mut().and_then(|t| t.asker.as_deref_mut());
        if asker.is_some_and(|asker| self.resolve(Provider::Claude, &mut asker.claude).is_err()) {
            spec.title = None;
        }
        match provider {
            Provider::Claude => Ok(Box::new(claude::ClaudeDriver::start_on(spec, sink, Arc::clone(&self.clock))?)),
            Provider::Agy => agy::AgyDriver::host(spec, sink, Arc::clone(&self.clock)),
            Provider::Codex => Ok(Box::new(codex::CodexDriver::start_on(spec, sink, Arc::clone(&self.clock))?)),
        }
    }

    fn probe(&self, provider: Provider, mut spec: DriverSpec, done: ProbeDone) {
        if let Err(err) = self.resolve(provider, &mut spec) {
            return done(Err(err));
        }
        match provider {
            Provider::Claude => claude::ClaudeDriverFactory.probe(provider, spec, done),
            Provider::Agy => agy::AgyDriverFactory.probe(provider, spec, done),
            Provider::Codex => codex::CodexDriverFactory.probe(provider, spec, done),
        }
    }

    fn regenerate_title(&self, mut spec: DriverSpec, description: String, done: TitleDone) {
        match self.resolve(Provider::Claude, &mut spec) {
            Ok(()) => claude::ClaudeDriverFactory.regenerate_title(spec, description, done),
            Err(_) => done(Err(TitleFailure::Missing)),
        }
    }

    fn native(&self, provider: Provider, mut spec: DriverSpec, call: NativeCall) -> Result<NativeDone, DriverError> {
        if !provider.forks_natively() {
            return Err(DriverError::Unsupported(format!("{} changes no sessions of its own", provider.as_str())));
        }
        self.resolve(provider, &mut spec)?;
        codex::CodexDriverFactory.native(provider, spec, call)
    }

    fn titles_opted_out(&self, mut spec: DriverSpec) -> bool {
        self.with_login(Provider::Claude, &mut spec);
        claude::titles_opted_out(&spec)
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
    fn a_login_environment_is_probed_once() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let login = LoginEnv::probing(move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Some(vec![("PATH".to_owned(), "/p".to_owned())])
        });
        assert_eq!((login.path(), login.path()), (Some("/p".to_owned()), Some("/p".to_owned())));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn the_probe_reads_every_variable_between_its_sentinels() {
        let printed = "profile chatter\u{1}PATH=/a:/b\0AGY_CLI_AUTO_COMPACT_OVERRIDE=100%\0MULTI=x\ny=z\0\u{1}more";
        let vars = parse_env(printed).unwrap_or_default();
        let names: Vec<&str> = vars.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["PATH", "AGY_CLI_AUTO_COMPACT_OVERRIDE", "MULTI"]);
        assert_eq!(vars[2].1, "x\ny=z", "a value keeps its newlines and `=`");
        assert_eq!(parse_env("no sentinels"), None);
    }

    #[test]
    fn a_cli_gets_only_the_login_variables_the_app_lacks() {
        let login: Vec<(String, String)> = [
            ("PATH", "/login"),
            ("AGY_CLI_AUTO_COMPACT_OVERRIDE", "100%"),
            ("HOME", "/home/u"),
            ("SHLVL", "2"),
            ("CLAUDE_CODE_SESSION_ID", "s"),
            ("CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS", "0"),
            ("ANTHROPIC_BASE_URL", "http://proxy"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
        let got = login_extras(&login, Provider::Claude, |k| k == "HOME", &["CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS"]);
        let names: Vec<&str> = got.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["ANTHROPIC_BASE_URL"]);
        let got = login_extras(&login, Provider::Agy, |k| k == "HOME", &[]);
        let names: Vec<&str> = got.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["AGY_CLI_AUTO_COMPACT_OVERRIDE"]);
    }

    fn vars(names: &[&str]) -> Vars {
        names.iter().map(|k| ((*k).to_owned(), "login".to_owned())).collect()
    }

    fn passed(provider: Provider, login: &Vars) -> Vec<String> {
        login_extras(login, provider, |_| false, &[]).into_iter().map(|(k, _)| k).collect()
    }

    #[test]
    fn a_login_export_never_moves_a_clis_store_away_from_the_watched_roots() {
        let login = vars(&["CLAUDE_CONFIG_DIR", "CCM_AGY_ROOT", "CCM_AGY_HOME", "EDITOR"]);
        for provider in [Provider::Claude, Provider::Agy] {
            assert_eq!(passed(provider, &login), ["EDITOR"], "{provider:?}: the app's resolved roots win");
        }
    }

    #[test]
    fn a_login_export_of_one_providers_settings_never_reaches_the_other() {
        let login = vars(&[
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_BASE_URL",
            "CLAUDE_CODE_USE_BEDROCK",
            "CLAUDECODE_THEME",
            "AGY_CLI_AUTO_COMPACT_OVERRIDE",
            "GEMINI_API_KEY",
            "ANTIGRAVITY_TOKEN",
            "HTTPS_PROXY",
        ]);
        assert_eq!(
            passed(Provider::Claude, &login),
            ["ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDE_CODE_USE_BEDROCK", "CLAUDECODE_THEME", "HTTPS_PROXY"]
        );
        assert_eq!(passed(Provider::Agy, &login), ["AGY_CLI_AUTO_COMPACT_OVERRIDE", "GEMINI_API_KEY", "ANTIGRAVITY_TOKEN", "HTTPS_PROXY"]);
    }
}
