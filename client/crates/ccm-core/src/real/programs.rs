//! A Dock launch needs the login shell's PATH and provider settings. Session markers and harness variables must stay out of every CLI.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use ccm_domain::backend::TitleFailure;
use ccm_domain::session::{PARENT_ENV, SESSION_ENV};
use ccm_domain::{Event, Provider};

use crate::claude;
use crate::driver::{
    ChatDriver, DriverError, DriverFactory, DriverSpec, NativeCall, NativeDone, ProbeDone, Sink, TitleDone, UsageDone, UsageFailure,
};
use crate::hosts::Clis;
use crate::login_shell::{self, Vars};
use crate::opencode::{HOME_VAR, Home, NO_HOME};
use crate::util::lock;

use super::config::RealConfig;
use super::executable::{Found, Search, is_runnable};

/// What the shell keeps about itself rather than the user's settings: never handed on from the probe.
const SHELL_STATE: [&str; 4] = ["_", "OLDPWD", "PWD", "SHLVL"];

type StoreRoot = (&'static str, fn(&RealConfig) -> Option<&Path>);

/// Where the CLIs keep their sessions, which the app resolved for itself (`RealConfig`'s roots): a login export of
/// another would have a Dock-launched CLI write sessions outside the folders the app watches.
pub(super) const STORE_ROOTS: [StoreRoot; 5] = [
    ("CLAUDE_CONFIG_DIR", |cfg| cfg.claude_config_dir.as_deref()),
    ("CCM_AGY_ROOT", |cfg| Some(&cfg.agy_root)),
    ("CCM_AGY_HOME", |cfg| cfg.agy_home.as_deref().ok().or(cfg.home.as_deref())),
    ("CODEX_HOME", |cfg| Some(&cfg.codex_root)),
    // OpenCode's own variables are any shell's to have; `RealFactory::resolve` holds its CLI to the app's folders.
    (HOME_VAR, |cfg| cfg.opencode.as_ref().and_then(|home| home.data.ancestors().nth(2))),
];

/// The prefixes of the other provider's settings and credentials: a login export of one CLI's key never reaches the other.
/// OpenCode runs every vendor's models, so no vendor's key is foreign to it.
fn foreign_prefixes(provider: Provider) -> &'static [&'static str] {
    match provider {
        Provider::Claude => &["AGY_", "GEMINI_"],
        Provider::Agy => &["ANTHROPIC_", "CLAUDE"],
        Provider::Codex => &["ANTHROPIC_", "CLAUDE", "AGY_", "GEMINI_"],
        Provider::OpenCode => &[],
    }
}

/// The login shell's environment, asked for at most once.
pub struct LoginEnv {
    probe: Box<dyn Fn() -> Option<Vars> + Send + Sync>,
    found: OnceLock<Vars>,
    /// Asked of a shell, rather than what the caller already knew.
    asked: bool,
}

impl LoginEnv {
    /// Asks `$SHELL -lc` (the login profile, where Homebrew's shellenv and the user's exports live) on first use; the
    /// app's choice.
    pub fn login_shell() -> LoginEnv {
        LoginEnv::probing(login_shell::login)
    }

    /// A login environment of only `path` (none when `None`), running nothing: tests, and a caller that knows the PATH.
    pub fn with_path(path: Option<String>) -> LoginEnv {
        LoginEnv::fixed(path.map(|p| ("PATH".to_owned(), p)).into_iter().collect())
    }

    /// Answers `vars` and runs nothing.
    pub fn fixed(vars: Vars) -> LoginEnv {
        LoginEnv { asked: false, ..LoginEnv::probing(move || Some(vars.clone())) }
    }

    /// Asks `probe` on first use; `None` is a probe that failed, which reads as an empty environment.
    pub fn probing(probe: impl Fn() -> Option<Vars> + Send + Sync + 'static) -> LoginEnv {
        LoginEnv { probe: Box::new(probe), found: OnceLock::new(), asked: true }
    }

    /// How a CLI is looked up on this PATH, and so what a missing one's error advises: a login profile, or the shell
    /// that started `ccm`. The owner cannot tell, since the desktop's sessions run in the daemon.
    fn search(&self) -> Search {
        if self.asked { Search::APP } else { Search::CLI }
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

/// A login shell can supply missing provider settings, but cannot override launch settings or restore scrubbed markers.
pub fn login_extras(login: &[(String, String)], provider: Provider, inherited: impl Fn(&str) -> bool, own: &[&str]) -> Vars {
    let foreign = foreign_prefixes(provider);
    let mine = |k: &str| !foreign.iter().any(|p| k.starts_with(p)) && !own.contains(&k);
    missing_from_login(login, inherited).filter(|(k, _)| mine(k)).collect()
}

/// The login variables any child may take: those this process lacks, but for the shell's own, the PATH, session markers
/// and the store roots the app resolved.
fn missing_from_login(login: &[(String, String)], inherited: impl Fn(&str) -> bool) -> impl Iterator<Item = (String, String)> {
    login
        .iter()
        .filter(|(k, _)| k != "PATH" && !SHELL_STATE.contains(&k.as_str()) && !is_marker(k))
        .filter(move |(k, _)| !STORE_ROOTS.iter().any(|(key, _)| k == key) && !inherited(k))
        .cloned()
}

// Claude mixes session metadata with user configuration under CLAUDE_CODE_.
const SESSION_MARKERS: &[&str] = &[
    SESSION_ENV,
    PARENT_ENV,
    ccm_domain::backend::run::ID,
    ccm_domain::backend::run::RUN,
    ccm_domain::backend::run::ATTEMPT,
    ccm_domain::backend::run::SLOT,
    "CCM_BRIDGE_READY",
    "CCM_WRITE_SNAPS",
    "CCM_SNAPS_ONLY",
    "CCM_APP_TESTS",
    "CCM_TEST_HELPER",
    "CCM_REQUIRE_HEADLESS",
    "CODEX_THREAD_ID",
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
    "OPENCODE",
    "OPENCODE_CLIENT",
    "OPENCODE_SESSION_ID",
    "OPENCODE_TERMINAL",
];

fn is_marker(key: &str) -> bool {
    SESSION_MARKERS.contains(&key) || ["ANTIGRAVITY_", "CCM_LIVE_"].iter().any(|prefix| key.starts_with(prefix))
}

/// Names to remove from a daemon or worker before applying the worker's own session and sandbox settings.
pub fn scrubbed(inherited: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut names: Vec<String> = inherited.into_iter().filter(|k| is_marker(k)).collect();
    names.sort();
    names.dedup();
    names
}

/// What the lookup needs, some of it changed by Settings while the app runs.
pub(super) struct Programs {
    pub(super) claude: Option<PathBuf>,
    pub(super) claude_path: Mutex<String>,
    /// Settings → Sessions → Antigravity's binary path; empty looks agy up.
    pub(super) agy: Mutex<String>,
    /// Settings → Sessions → Codex's binary path; empty looks codex up.
    pub(super) codex: Mutex<String>,
    /// Settings → Sessions → OpenCode's binary path; empty looks opencode up.
    pub(super) opencode: Mutex<String>,
    /// agy's `HOME`, or why this copy may not start agy.
    pub(super) agy_home: Result<PathBuf, String>,
    pub(super) opencode_home: Option<Home>,
    pub(super) home: Option<PathBuf>,
    pub(super) login: Arc<LoginEnv>,
}

impl Programs {
    /// `Event::Program` for each provider whose binary Settings names: what a start would run now, or why none would.
    pub(super) fn found(&self) -> [Event; 3] {
        [Provider::Agy, Provider::Codex, Provider::OpenCode]
            .map(|provider| Event::Program { provider, found: self.find(provider).map(|found| found.program.display().to_string()) })
    }

    fn find(&self, provider: Provider) -> Result<Found, String> {
        let explicit = match provider {
            Provider::Claude => self.claude.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| lock(&self.claude_path).clone()),
            Provider::Agy => {
                self.agy_home.as_ref().map_err(Clone::clone)?;
                lock(&self.agy).clone()
            }
            Provider::Codex => lock(&self.codex).clone(),
            Provider::OpenCode => lock(&self.opencode).clone(),
        };
        self.login.search().find(provider.as_str(), &explicit, self.home.as_deref(), self.login.path().as_deref(), is_runnable)
    }
}

/// `Clis` on the program each provider has now, so a Settings change applies to the next start.
pub(super) struct RealFactory {
    pub(super) programs: Arc<Programs>,
    pub(super) clis: Clis,
}

impl RealFactory {
    /// `spec` running the program a start would find now, on its `PATH`, with the login variables the app lacks first
    /// so the launch's own `env` still wins. OpenCode's then names the app's folders wherever that environment does not.
    fn resolve(&self, provider: Provider, spec: &mut DriverSpec) -> Result<(), DriverError> {
        let found = self.programs.find(provider).map_err(DriverError::Spawn)?;
        spec.program = found.program;
        self.with_login(provider, spec);
        spec.env.extend(found.path.map(|path| ("PATH".to_owned(), path)));
        if provider == Provider::OpenCode {
            let home = self.programs.opencode_home.as_ref().ok_or_else(|| DriverError::Refused(NO_HOME.into()))?;
            let env = spec.environment(&[]);
            spec.env.extend(home.env(|key| env.get(key).map(OsString::from), self.programs.home.as_deref()));
        }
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
    fn prepare(&self, provider: Provider, spec: &mut DriverSpec) -> Result<(), DriverError> {
        self.resolve(provider, spec)?;
        // The Claude a Codex host asks titles of is found as a Claude host is; with none, the session goes untitled.
        let asker = spec.title.as_mut().and_then(|t| t.asker.as_deref_mut());
        if asker.is_some_and(|asker| self.resolve(Provider::Claude, &mut asker.claude).is_err()) {
            spec.title = None;
        }
        Ok(())
    }

    fn start(&self, provider: Provider, mut spec: DriverSpec, sink: Sink) -> Result<Box<dyn ChatDriver>, DriverError> {
        self.prepare(provider, &mut spec)?;
        self.clis.start(provider, spec, sink)
    }

    fn probe(&self, provider: Provider, mut spec: DriverSpec, done: ProbeDone) {
        match self.resolve(provider, &mut spec) {
            Ok(()) => self.clis.probe(provider, spec, done),
            Err(err) => done(Err(err)),
        }
    }

    /// A provider whose program is not found (or that this copy may not run) is missing, never an error.
    fn usage(&self, provider: Provider, mut spec: DriverSpec, done: UsageDone) {
        match self.resolve(provider, &mut spec) {
            Ok(()) => self.clis.usage(provider, spec, done),
            Err(_) => done(Err(UsageFailure::Missing)),
        }
    }

    fn regenerate_title(&self, mut spec: DriverSpec, description: String, done: TitleDone) {
        match self.resolve(Provider::Claude, &mut spec) {
            Ok(()) => self.clis.regenerate_title(spec, description, done),
            Err(_) => done(Err(TitleFailure::Missing)),
        }
    }

    fn native(&self, provider: Provider, mut spec: DriverSpec, call: NativeCall) -> Result<NativeDone, DriverError> {
        self.resolve(provider, &mut spec)?;
        self.clis.native(provider, spec, call)
    }

    fn titles_opted_out(&self, mut spec: DriverSpec) -> bool {
        self.with_login(Provider::Claude, &mut spec);
        self.clis.titles_opted_out(spec)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubbing_keeps_provider_configuration() {
        let markers = [
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDE_CODE_HOST_WORKTREE",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_CODE_SSE_PORT",
            "CLAUDE_PID",
        ];
        let config = [
            "AGY_HOME",
            "AGY_CLI_FORCE_FILE_TOKEN_STORAGE",
            "AGY_CLI_DISABLE_AUTO_UPDATE",
            "CCM_AGY_HOME",
            "CCM_AGY_ROOT",
            "CODEX_HOME",
            "CODEX_THREAD_ID_SUFFIX",
            "CCM_WRITE_SNAPS_SUFFIX",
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

    /// A `Dock` launch's login shell, or another app copy's environment, can name other folders than the ones the app reads.
    #[test]
    fn an_opencode_runs_on_the_folders_the_app_reads_with_every_vendors_keys() {
        let user = std::env::home_dir();
        let own = Home::from_vars(|key| std::env::var_os(key), user.as_deref()).unwrap().unwrap();
        let at = |dir: &str| Home::from_vars(|key| (key == HOME_VAR).then(|| dir.into()), None).unwrap().unwrap();
        let exported = [
            ("XDG_DATA_HOME", "/login"),
            ("OPENCODE_DB", "/login/my.db"),
            ("OPENCODE_CONFIG_DIR", "/login/config"),
            ("ANTHROPIC_API_KEY", "a"),
            ("GEMINI_API_KEY", "g"),
        ];
        let exported: Vars = exported.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        for home in [own, at("/sandbox")] {
            for login in [Vec::new(), exported.clone()] {
                let factory = factory("/usr/bin/env", home.clone(), user.clone(), LoginEnv::fixed(login.clone()));
                let mut spec = spec();
                factory.prepare(Provider::OpenCode, &mut spec).unwrap();
                let printed = String::from_utf8(spec.command(&[], &[]).output().unwrap().stdout).unwrap();
                let printed: std::collections::BTreeMap<&str, &str> = printed.lines().filter_map(|l| l.split_once('=')).collect();
                let env = spec.environment(&[]);
                for key in ["HOME", "PATH", "XDG_DATA_HOME", "OPENCODE_DB", "OPENCODE_CONFIG_DIR", "ANTHROPIC_API_KEY"] {
                    assert_eq!(env.get(key).map(String::as_str), printed.get(key).copied(), "{key} is what the program itself is given");
                }
                let read = Home::from_vars(|key| env.get(key).map(Into::into), env.get("HOME").map(Path::new)).unwrap();
                assert_eq!(read.as_ref(), Some(&home), "login {login:?}");
                assert!(login.is_empty() || env["GEMINI_API_KEY"] == "g" && env["ANTHROPIC_API_KEY"] == "a", "OpenCode runs them all");
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_opencode_of_the_desktop_app_is_shown_and_started_until_one_is_installed() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let program = |path: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let path = dir.path().join("bin").display().to_string();
        let login = vec![("PATH".to_owned(), path.clone())];
        let home = Home::from_vars(|key| (key == HOME_VAR).then(|| dir.path().into()), None).unwrap().unwrap();
        let factory = factory("", home, Some(dir.path().into()), LoginEnv::probing(move || Some(login.clone())));
        for runs in ["Applications/OpenCode.app/Contents/Resources/opencode-cli", "bin/opencode"].into_iter().map(program) {
            let [.., Event::Program { provider: Provider::OpenCode, found }] = factory.programs.found() else { panic!() };
            assert_eq!(found, Ok(runs.display().to_string()), "what Settings shows");
            let mut spec = spec();
            factory.prepare(Provider::OpenCode, &mut spec).unwrap();
            assert_eq!((spec.program.clone(), &spec.environment(&[])["PATH"]), (runs, &path), "what starts");
        }
    }

    fn factory(opencode: &str, opencode_home: Home, home: Option<PathBuf>, login: LoginEnv) -> RealFactory {
        let programs = Programs {
            claude: None,
            claude_path: Mutex::default(),
            agy: Mutex::default(),
            codex: Mutex::default(),
            opencode: Mutex::new(opencode.into()),
            agy_home: Ok(PathBuf::new()),
            opencode_home: Some(opencode_home),
            home,
            login: Arc::new(login),
        };
        RealFactory { programs: Arc::new(programs), clis: Clis { clock: crate::hosts::wall_clock() } }
    }

    fn spec() -> DriverSpec {
        DriverSpec {
            session: ccm_domain::SessionId::new("s").unwrap(),
            cwd: std::env::temp_dir(),
            moved: false,
            resume: false,
            program: PathBuf::new(),
            program_args: Vec::new(),
            env: Vec::new(),
            env_remove: vec!["ANTHROPIC_API_KEY".into()],
            model: None,
            effort: None,
            mode: None,
            ultracode: None,
            fast: None,
            title: None,
            permissions: Default::default(),
            start_service: false,
            returned: Vec::new(),
        }
    }

    fn vars(names: &[&str]) -> Vars {
        names.iter().map(|k| ((*k).to_owned(), "login".to_owned())).collect()
    }

    fn passed(provider: Provider, login: &Vars) -> Vec<String> {
        login_extras(login, provider, |_| false, &[]).into_iter().map(|(k, _)| k).collect()
    }

    #[test]
    fn login_exports_cannot_restore_scrubbed_markers() {
        let login = vars(&[
            "ANTIGRAVITY_TOKEN",
            "CODEX_THREAD_ID",
            "OPENCODE",
            "OPENCODE_SESSION_ID",
            "CCM_WRITE_SNAPS",
            "CCM_SESSION_ID",
            "CCM_PARENT_SESSION_ID",
            "EDITOR",
        ]);
        for provider in [Provider::Claude, Provider::Agy, Provider::Codex, Provider::OpenCode] {
            assert_eq!(passed(provider, &login), ["EDITOR"], "{provider:?}");
        }
    }

    #[test]
    fn a_login_export_never_moves_a_clis_store_away_from_the_watched_roots() {
        let login = vars(&["CLAUDE_CONFIG_DIR", "CCM_AGY_ROOT", "CCM_AGY_HOME", "CODEX_HOME", "CCM_OPENCODE_HOME", "EDITOR"]);
        for provider in [Provider::Claude, Provider::Agy, Provider::Codex, Provider::OpenCode] {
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
            "HTTPS_PROXY",
        ]);
        assert_eq!(
            passed(Provider::Claude, &login),
            ["ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL", "CLAUDE_CODE_USE_BEDROCK", "CLAUDECODE_THEME", "HTTPS_PROXY"]
        );
        assert_eq!(passed(Provider::Agy, &login), ["AGY_CLI_AUTO_COMPACT_OVERRIDE", "GEMINI_API_KEY", "HTTPS_PROXY"]);
        assert_eq!(passed(Provider::Codex, &login), ["HTTPS_PROXY"]);
    }
}
