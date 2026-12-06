//! `--live-lanes`: the L4 suite's headless `--realtime` run of the real backend, confined to the agents' lanes. It is
//! fail-closed: `live_lanes` refuses unless every rule holds (a headless realtime run, `lanes::claimed`, Rune's folders
//! under a scratch root), builds the backend's config from the lanes alone, and the `LiveLanes` decorator refuses what
//! could reach past them. Its stderr `ccm-live:` lines tell the harness what to check and clean up after.

mod lanes;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ccm_core::persist::{ConfigDir, Opener, RecordingOpener};
use ccm_core::real::lanes as lane_guard;
use ccm_core::real::{LoginPath, RealConfig, os_offset_at, wall_clock};
use ccm_core::{Backend, Event, RealBackend};
use rune::dirs::AppDirs;

use lanes::LiveLanes;

pub const REALTIME: &str = "a live run needs a headless --realtime run (--script and --tree with --realtime)";
const ROOT: &str = "a live run needs RUNE_DIRS_ROOT: an existing folder under the temp dir or this checkout's client/target, never \
                    under ~/Library, ~/.claude, ~/.gemini or <config>/claude-code-manager";
pub const OUTSIDE: &str = "a live run starts sessions only in a folder inside its CLI's lane";
pub const REFUSED: &str = "a live run deletes nothing and opens no other app";
pub const SESSION: &str = "ccm-live: session";
pub const REKEYED: &str = "ccm-live: rekeyed";
pub const FORKED: &str = "ccm-live: forked";
pub const GROUP: &str = "ccm-live: group";
pub const SHUT_DOWN: &str = "ccm-live: shut down";

/// Rune's folders for the live run, apart from the installed app's even under one root.
const LIVE_ID: &str = "claude-code-manager.live";

/// The real backend on the claimed lanes, its own folders under `RUNE_DIRS_ROOT`.
pub fn live_lanes() -> Result<Arc<dyn Backend>, String> {
    // `rune::extra_args` leaves out Rune's own flags, `--realtime` among them.
    if !rune::is_headless() || !std::env::args().any(|a| a == "--realtime") {
        return Err(REALTIME.to_owned());
    }
    let lanes = lane_guard::claimed()?;
    let home = std::env::home_dir().ok_or(ROOT)?;
    let config_home = lane_guard::config_home(std::env::var_os("XDG_CONFIG_HOME").as_deref(), &home);
    scratch_root(std::env::var_os(rune::dirs::ROOT_ENV).as_deref(), &home, &config_home, &scratch_places())?;
    let dirs = AppDirs::new(LIVE_ID).filter(AppDirs::is_rooted).ok_or(ROOT)?;
    for dir in [dirs.config(), dirs.cache()] {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let config = RealConfig {
        claude_root: lanes.claude.clone(),
        claude_config_dir: Some(lanes.claude.clone()),
        agy_root: lanes.agy_store(),
        agy_home: Ok(lanes.agy_home.clone()),
        config_dir: ConfigDir::new(dirs.config()),
        cache_dir: Some(dirs.cache().to_path_buf()),
        claude_binary: None,
        // Claude's lane login lives in the Keychain, which a moved HOME would not reach.
        home: Some(home),
        login_path: Arc::new(LoginPath::fixed(std::env::var("PATH").ok())),
        opener: Arc::new(RecordingOpener::new()) as Arc<dyn Opener>,
        dev_build: true,
        local_offset: os_offset_at(),
        clock: wall_clock(),
        poll_interval: Some(ccm_core::timing::DISCOVERY_POLL),
    };
    let real = Arc::new(RealBackend::new(config)?);
    let groups = Arc::clone(&real);
    Ok(Arc::new(LiveLanes::new(real, lanes, Box::new(move |session| groups.pgid(session)))))
}

/// Where a scratch root may lie, canonical: the temp dir and this checkout's `client/target`.
fn scratch_places() -> Vec<PathBuf> {
    [Some(std::env::temp_dir()), lane_guard::checkout().map(|c| c.join("client").join("target"))]
        .into_iter()
        .flatten()
        .filter_map(|dir| dir.canonicalize().ok())
        .collect()
}

/// `root`, canonical, when it is an existing folder strictly inside one of `allowed` (canonical) and under none of
/// `home`'s Library, .claude and .gemini or `config_home`'s claude-code-manager; `ROOT` otherwise.
fn scratch_root(root: Option<&OsStr>, home: &Path, config_home: &Path, allowed: &[PathBuf]) -> Result<PathBuf, &'static str> {
    let root = root.filter(|r| !r.is_empty()).map(Path::new).filter(|r| r.is_absolute()).ok_or(ROOT)?;
    let root = root.canonicalize().ok().filter(|r| r.is_dir()).ok_or(ROOT)?;
    let refused = [home.join("Library"), home.join(".claude"), home.join(".gemini"), config_home.join("claude-code-manager")];
    // A refused place may itself be a symlink, so its canonical form is checked as well as its spelling.
    let under_refused = refused.iter().any(|dir| root.starts_with(dir) || dir.canonicalize().is_ok_and(|dir| root.starts_with(dir)));
    let inside_allowed = allowed.iter().any(|dir| root != *dir && root.starts_with(dir));
    if inside_allowed && !under_refused { Ok(root) } else { Err(ROOT) }
}

/// The `ccm-live:` line an event the harness follows calls for: a new, renamed or forked session.
fn live_line(event: &Event) -> Option<String> {
    match event {
        Event::SessionCreated { session, provider, .. } => Some(format!("{SESSION} {} {session}", provider.as_str())),
        Event::SessionRekeyed { from, to } => Some(format!("{REKEYED} {from} {to}")),
        Event::Forked { made: Ok(made), .. } => Some(format!("{FORKED} {made}")),
        _ => None,
    }
}

/// The line naming the process group a session's CLI runs in, so the harness can check it is gone after the run.
fn group_line(pgid: i32, session: &ccm_domain::SessionId) -> String {
    format!("{GROUP} {pgid} {session}")
}

#[cfg(test)]
mod tests;
