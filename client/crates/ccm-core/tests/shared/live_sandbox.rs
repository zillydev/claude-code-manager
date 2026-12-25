//! One live test's sandbox (`make test-client-live`): a fresh `TempDir` holding Claude's config dir, signed in by the
//! inherited `CLAUDE_CODE_OAUTH_TOKEN`, a `HOME` for agy holding a copy of only the auth and settings files under
//! `$CCM_LIVE_AGY_AUTH` (a signed-in `.gemini`), and a `CODEX_HOME` holding a fresh `config.toml` and, when the runner
//! handed one down, a copy of `$CCM_LIVE_CODEX_AUTH` (Codex's `auth.json` with an empty refresh token). Nothing a test
//! runs reads or writes another test's folders or the user's own `~/.claude`, `~/.gemini` and `~/.codex`: the sandbox holds to `Scratch`'s rule before a CLI runs in it. Shared by
//! `ccm-core`'s integration tests and `ccm-app`'s live walks, with `record`, where both note what `live-tests.sh` checks
//! for orphans, and `tally`, which prints the line `live-tests.sh` counts each provider's run and skipped tests by.

use std::io::Write;
use std::path::{Path, PathBuf};

use ccm_core::real::scratch::{self, Scratch};
use ccm_domain::Provider;

pub const TOKEN_ENV: &str = "CLAUDE_CODE_OAUTH_TOKEN";
pub const AGY_AUTH_ENV: &str = "CCM_LIVE_AGY_AUTH";
pub const RUN_ENV: &str = "CCM_LIVE_RUN";
pub const CODEX_AUTH_ENV: &str = "CCM_LIVE_CODEX_AUTH";
const RUNNER: &str = "run client/scripts/live-tests.sh (make test-client-live)";
/// Starts the line `tally` prints: `ccm-live-test: ran <provider> <name>` or `ccm-live-test: skipped <provider> <name>: <why>`.
pub const TALLY: &str = "ccm-live-test:";

/// Codex's settings in every sandbox, never the user's (whose `notify` and MCP servers would run on every turn): the
/// default level `low`, the sign-in read from `auth.json`, and no temp folder writable under `workspace-write`, so a
/// write outside the working folder (still inside the sandbox) asks for approval.
const CODEX_CONFIG: &str = "model_reasoning_effort = \"low\"
cli_auth_credentials_store = \"file\"

[sandbox_workspace_write]
exclude_tmpdir_env_var = true
exclude_slash_tmp = true
";

/// What is copied from `$CCM_LIVE_AGY_AUTH`; the sign-in first, which must be there.
const AGY_FILES: [&str; 8] = [
    "antigravity-cli/antigravity-oauth-token",
    "antigravity-cli/settings.json",
    "antigravity-cli/installation_id",
    "antigravity-cli/jetski_state.pbtxt",
    "config/config.json",
    "config/mcp_config.json",
    "config/.migrated",
    "config/projects/default-cli-project.json",
];

pub struct Sandbox {
    _dir: tempfile::TempDir,
    /// The sandbox folder, canonical.
    pub root: PathBuf,
    /// `CLAUDE_CONFIG_DIR` and Claude's root.
    pub claude: PathBuf,
    /// agy's `HOME`.
    pub agy_home: PathBuf,
}

impl Sandbox {
    /// A signed-in sandbox, or a panic naming the runner when the token, agy's sign-in or the run folder was not handed
    /// down, or naming the rule a folder broke.
    pub fn new() -> Sandbox {
        assert!(std::env::var(TOKEN_ENV).is_ok_and(|t| !t.is_empty()), "{TOKEN_ENV} is unset: {RUNNER}");
        let auth = agy_auth();
        let scratch = Scratch::from_env().unwrap();
        // In the run's folder, which the runner removes once the tests stopped: a test killed before its `Drop` leaves no
        // copy of a sign-in behind. Checked before anything is written in it.
        let run = scratch.check(RUN_ENV, &run_dir()).unwrap_or_else(|e| panic!("{e}"));
        let dir = tempfile::Builder::new().prefix("ccm-live-").tempdir_in(&run).unwrap();
        let root = scratch.check("the sandbox", dir.path()).unwrap_or_else(|e| panic!("{e}"));
        let claude = root.join("claude");
        std::fs::create_dir(&claude).unwrap();
        // The cheapest model, as every turn here only checks what the CLI and the backend do with it, and the thinking
        // summaries the user's own settings ask for (`get_settings`' `showThinkingSummaries`).
        std::fs::write(claude.join("settings.json"), "{\"model\": \"haiku\", \"showThinkingSummaries\": true}\n").unwrap();
        let codex = root.join("codex");
        std::fs::create_dir(&codex).unwrap();
        std::fs::write(codex.join("config.toml"), CODEX_CONFIG).unwrap();
        if let Some(signed) = codex_auth(&run) {
            let to = codex.join("auth.json");
            std::fs::copy(&signed, &to).unwrap_or_else(|e| panic!("{}: {e}", signed.display()));
            std::fs::set_permissions(&to, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        }
        let agy_home = root.join("agy-home");
        for file in AGY_FILES {
            let (from, to) = (auth.join(file), agy_home.join(".gemini").join(file));
            if plain_file(&from) {
                std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                std::fs::copy(&from, &to).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
            }
        }
        let settings = agy_home.join(".gemini/antigravity-cli/settings.json");
        let mut config: serde_json::Value =
            if settings.exists() { serde_json::from_slice(&std::fs::read(&settings).unwrap()).unwrap() } else { serde_json::json!({}) };
        config["model"] = serde_json::json!("Gemini Carbon (Low)");
        std::fs::write(settings, serde_json::to_vec(&config).unwrap()).unwrap();
        scratch.check("the sandbox", &root).unwrap_or_else(|e| panic!("{e}"));
        Sandbox { _dir: dir, root, claude, agy_home }
    }

    /// agy's store under its home.
    pub fn agy_store(&self) -> PathBuf {
        ccm_core::real::agy_store(&self.agy_home)
    }

    /// Codex's home (`CODEX_HOME`): discovery reads it and every `codex` the backend runs keeps its threads there.
    pub fn codex_root(&self) -> PathBuf {
        self.root.join("codex")
    }

    /// A new folder `name` for `provider`'s sessions to start in, canonical.
    pub fn workdir(&self, provider: Provider, name: &str) -> PathBuf {
        let dir = self.root.join(format!("work-{}-{name}", provider.as_str()));
        std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        dir.canonicalize().unwrap()
    }
}

/// `$CCM_LIVE_AGY_AUTH`, canonical: a signed-in `.gemini` that resolves inside `<config>/claude-code-manager` (the agents'
/// agy home), never one a symlink takes to the user's own `~/.gemini`.
fn agy_auth() -> PathBuf {
    let home = std::env::home_dir().unwrap();
    let agents = scratch::config_home(&home).join("claude-code-manager").canonicalize();
    let auth = std::env::var_os(AGY_AUTH_ENV).map(PathBuf::from).and_then(|dir| dir.canonicalize().ok());
    let auth = auth.filter(|dir| agents.as_ref().is_ok_and(|agents| dir.starts_with(agents) && dir != agents));
    let auth = auth.unwrap_or_else(|| panic!("{AGY_AUTH_ENV} names no folder inside <config>/claude-code-manager: {RUNNER}"));
    assert!(plain_file(&auth.join(AGY_FILES[0])), "{} is no signed-in .gemini: {RUNNER}", auth.display());
    auth
}

/// Whether `path` (under a canonical folder) is a regular file; one that is a symlink, or is reached through one, fails
/// the test, since the sandbox copies only plain files from inside the agents' agy home.
fn plain_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return false };
    assert!(!meta.file_type().is_symlink(), "{} is a symlink: the sandbox copies only plain files", path.display());
    assert!(path.canonicalize().is_ok_and(|p| p == path), "{} is reached through a symlink", path.display());
    meta.file_type().is_file()
}

/// `$CCM_LIVE_CODEX_AUTH`, canonical: a plain file the runner wrote in `run`, the run's folder, which it removes once
/// the tests stopped; `None` when the runner found no codex or no Codex sign-in.
fn codex_auth(run: &Path) -> Option<PathBuf> {
    let auth = PathBuf::from(std::env::var_os(CODEX_AUTH_ENV)?).canonicalize().ok()?;
    assert!(auth.starts_with(run) && plain_file(&auth), "{} is no Codex sign-in the runner wrote: {RUNNER}", auth.display());
    Some(auth)
}

/// `$CCM_LIVE_RUN`, where `live-tests.sh` reads what to check once every test is done: a run that could not record
/// it never starts.
pub fn run_dir() -> PathBuf {
    let run = std::env::var_os(RUN_ENV).map(PathBuf::from).filter(|p| p.is_dir());
    run.unwrap_or_else(|| panic!("{RUN_ENV} names no folder: {RUNNER}"))
}

/// Runs `body` as `provider`'s live test or walk `name`, then prints `ccm-live-test: ran`; a Codex one with no Codex
/// sign-in handed down prints `ccm-live-test: skipped` instead of running, so `live-tests.sh` never counts it as run.
pub fn tally<T>(provider: Provider, name: &str, body: impl FnOnce() -> T) -> Option<T> {
    let provider_name = provider.as_str();
    if provider == Provider::Codex && std::env::var_os(CODEX_AUTH_ENV).is_none_or(|v| v.is_empty()) {
        eprintln!("{TALLY} skipped {provider_name} {name}: the runner found no codex on PATH or no Codex sign-in in ~/.codex");
        return None;
    }
    let done = body();
    eprintln!("{TALLY} ran {provider_name} {name}");
    Some(done)
}

/// Notes `lines` in a new file of its own under `$CCM_LIVE_RUN/<kind>/` (`groups`: process groups; `sessions`: ids),
/// so tests running at once never write one file.
pub fn record(kind: &str, lines: &[String]) {
    record_in(&run_dir(), kind, lines);
}

/// `record` under the run folder `run`.
pub fn record_in(run: &Path, kind: &str, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    let dir = run.join(kind);
    std::fs::create_dir_all(&dir).unwrap();
    let mut file = tempfile::Builder::new().prefix("record-").tempfile_in(&dir).unwrap();
    file.write_all(lines.iter().map(|line| format!("{line}\n")).collect::<String>().as_bytes()).unwrap();
    file.keep().unwrap();
}
