//! A headless run's real backend: the sessions, settings and CLIs a test laid out in its own folders. Fail-closed as
//! `--live` is: every folder the environment names (HOME, Claude's config dir, agy's home and store, the app's config
//! dir) must hold to `Scratch`'s rule, so a headless run never reads or writes the user's own.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ccm_core::RealBackend;
use ccm_core::opencode::{HOME_VAR, Home};
use ccm_core::persist::{ConfigDir, Opener, RecordingOpener};
use ccm_core::real::scratch::Scratch;
use ccm_core::real::{EnvRoots, LoginEnv, RealConfig, os_offset_at, wall_clock};

/// Where a headless run keeps its settings and session meta.
pub const CONFIG_ENV: &str = "CLAUDE_CODE_MANAGER_CONFIG_DIR";

/// The folders a sandboxed run's environment names.
pub struct Roots {
    pub home: PathBuf,
    pub claude: PathBuf,
    pub agy_home: PathBuf,
    pub agy_root: PathBuf,
    pub codex_root: PathBuf,
    /// Only where the environment names a folder for it: unnamed, it would be the user's own.
    pub opencode: Option<Home>,
}

/// The folders the environment names, each checked against `scratch`.
pub fn roots(scratch: &Scratch) -> Result<Roots, String> {
    let var = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
    let home = std::env::home_dir().ok_or("a sandboxed run needs HOME")?;
    let roots = EnvRoots::resolve(var, Some(&home))?;
    let claude = scratch.check("CLAUDE_CONFIG_DIR", &roots.claude_root)?;
    let agy_home = scratch.check("CCM_AGY_HOME", roots.agy_home.as_deref().unwrap_or(&home))?;
    let agy_root = scratch.check("agy's store", &roots.agy_root)?;
    let codex_root = scratch.check("CODEX_HOME", &roots.codex_root)?;
    let opencode = match var(HOME_VAR) {
        Some(dir) => {
            let dir = scratch.check(HOME_VAR, Path::new(&dir))?;
            Home::from_vars(|key| (key == HOME_VAR).then(|| dir.clone().into()), None).map_err(|e| e.to_string())?
        }
        None => None,
    };
    Ok(Roots { home, claude, agy_home, agy_root, codex_root, opencode })
}

/// The real backend on the folders a headless test run's environment names; CLIs from its `PATH`, started only in a
/// scratch folder.
pub fn sandboxed() -> Result<Arc<RealBackend>, String> {
    let scratch = Scratch::from_env()?;
    let Roots { home, claude, agy_home, agy_root, codex_root, opencode } = roots(&scratch)?;
    scratch.check("HOME", &home)?;
    // Checked as given, never made first: a folder made before the check would already have written outside.
    let config = std::env::var_os(CONFIG_ENV).map(PathBuf::from).ok_or_else(|| format!("a headless run needs {CONFIG_ENV}"))?;
    let config = scratch.check(CONFIG_ENV, &config)?;
    let config = RealConfig {
        claude_root: claude.clone(),
        claude_config_dir: Some(claude),
        agy_root,
        codex_root,
        opencode,
        agy_home: Ok(agy_home),
        config_dir: ConfigDir::new(config),
        cache_dir: None,
        open_cache: None,
        claude_binary: None,
        home: Some(home),
        login_env: Arc::new(LoginEnv::with_path(std::env::var("PATH").ok())),
        opener: Arc::new(RecordingOpener::new()) as Arc<dyn Opener>,
        dev_build: true,
        local_offset: os_offset_at(),
        clock: wall_clock(),
        poll_interval: Some(ccm_core::timing::DISCOVERY_POLL),
        shims: None,
        live: Some(scratch),
    };
    Ok(Arc::new(RealBackend::new(config)?))
}
