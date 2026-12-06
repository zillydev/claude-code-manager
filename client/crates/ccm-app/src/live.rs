//! `--live`: the live suite's headless `--realtime` run of the real backend on a test's own sandbox. It is fail-closed:
//! `live` refuses unless it is a headless realtime run and every folder the environment names (Rune's root, Claude's
//! config dir, agy's home and store) lies in a scratch place, so a live run never opens the user's `~/.claude`,
//! `~/.gemini` or `~/Library`. Its backend writes the `ccm-live:` lines the harness checks and cleans up after.

use std::path::PathBuf;
use std::sync::Arc;

use ccm_core::persist::{ConfigDir, Opener, RecordingOpener};
use ccm_core::real::scratch::Scratch;
use ccm_core::real::{EnvRoots, LoginPath, RealConfig, os_offset_at, wall_clock};
use ccm_core::{Backend, RealBackend};
use rune::dirs::AppDirs;

pub const REALTIME: &str = "a live run needs a headless --realtime run (--script and --tree with --realtime)";

/// Rune's folders for the live run, apart from the installed app's even under one root.
const LIVE_ID: &str = "claude-code-manager.live";

/// The real backend on the sandbox `CLAUDE_CONFIG_DIR` and `CCM_AGY_HOME` name, its own folders under `RUNE_DIRS_ROOT`,
/// every one of them and every host's working folder held to `Scratch`'s rule.
pub fn live() -> Result<Arc<dyn Backend>, String> {
    // `rune::extra_args` leaves out Rune's own flags, `--realtime` among them.
    if !rune::is_headless() || !std::env::args().any(|a| a == "--realtime") {
        return Err(REALTIME.to_owned());
    }
    let scratch = Scratch::from_env()?;
    let root = std::env::var_os(rune::dirs::ROOT_ENV).map(PathBuf::from).unwrap_or_default();
    scratch.check(rune::dirs::ROOT_ENV, &root)?;
    let var = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
    let home = std::env::home_dir().ok_or("a live run needs HOME")?;
    let roots = EnvRoots::resolve(var, Some(&home))?;
    let claude = scratch.check("CLAUDE_CONFIG_DIR", &roots.claude_root)?;
    let agy_home = scratch.check("CCM_AGY_HOME", roots.agy_home.as_deref().unwrap_or(&home))?;
    let agy_root = scratch.check("agy's store", &roots.agy_root)?;
    let dirs = AppDirs::new(LIVE_ID).filter(AppDirs::is_rooted).ok_or("Rune's folders are not under RUNE_DIRS_ROOT")?;
    for dir in [dirs.config(), dirs.cache()] {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        scratch.check("Rune's folder", dir)?;
    }
    let config = RealConfig {
        claude_root: claude.clone(),
        claude_config_dir: Some(claude),
        agy_root,
        agy_home: Ok(agy_home),
        config_dir: ConfigDir::new(dirs.config()),
        cache_dir: Some(dirs.cache().to_path_buf()),
        claude_binary: None,
        home: Some(home),
        login_path: Arc::new(LoginPath::fixed(std::env::var("PATH").ok())),
        opener: Arc::new(RecordingOpener::new()) as Arc<dyn Opener>,
        dev_build: true,
        local_offset: os_offset_at(),
        clock: wall_clock(),
        poll_interval: Some(ccm_core::timing::DISCOVERY_POLL),
        live: Some(scratch),
    };
    Ok(Arc::new(RealBackend::new(config)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_live_run_needs_a_headless_realtime_run() {
        assert_eq!(live().err().as_deref(), Some(REALTIME));
    }
}
