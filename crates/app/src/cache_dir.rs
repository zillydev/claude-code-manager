//! Where discovery keeps its cache file. The agent and guided copies only ever use the directory their scripts set,
//! so a test run never writes to, or reads a stale entry from, the user's own cache.

use std::path::{Path, PathBuf};

use claude_code_manager_core::store::paths;

use crate::agent_bridge::{self, Mode};

pub fn discover_cache_dir() -> Option<PathBuf> {
    let explicit = std::env::var_os(paths::CACHE_DIR_VAR).filter(|v| !v.is_empty()).map(PathBuf::from);
    resolve(agent_bridge::mode(), explicit, paths::default_cache_dir(), agent_bridge::real_home())
}

/// `None` keeps the cache in memory. A copy with no directory of its own, or one inside the real cache, gets none.
fn resolve(mode: Mode, explicit: Option<PathBuf>, default: Option<PathBuf>, real_home: Option<PathBuf>) -> Option<PathBuf> {
    if mode == Mode::Off {
        return explicit.or(default);
    }
    let dir = explicit.filter(|d| d.is_absolute())?;
    let real = real_home?.join("Library/Caches/claude-code-manager");
    let inside_real = |d: &Path| agent_bridge::within(d, &real) || agent_bridge::within(&real, d);
    (!inside_real(&dir)).then_some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch home with a `Library/Caches`, so the real cache's spellings resolve against existing dirs.
    fn home(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cm-cache-dir-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(d.join("Library/Caches")).unwrap();
        d
    }

    #[test]
    fn the_users_own_app_takes_the_explicit_dir_else_the_default() {
        let h = home("the_users_ow");
        let default = h.join("Library/Caches/claude-code-manager");
        assert_eq!(resolve(Mode::Off, None, Some(default.clone()), Some(h.clone())), Some(default.clone()));
        let explicit = h.join("elsewhere");
        assert_eq!(resolve(Mode::Off, Some(explicit.clone()), Some(default), Some(h.clone())), Some(explicit));
        std::fs::remove_dir_all(&h).ok();
    }

    #[test]
    fn a_copy_without_a_dir_of_its_own_caches_in_memory() {
        let h = home("a_copy_witho");
        let default = h.join("Library/Caches/claude-code-manager");
        assert_eq!(resolve(Mode::Agent, None, Some(default.clone()), Some(h.clone())), None);
        assert_eq!(resolve(Mode::Guided, None, Some(default), Some(h.clone())), None);
        assert_eq!(resolve(Mode::Agent, Some("relative/cache".into()), None, Some(h.clone())), None);
        std::fs::remove_dir_all(&h).ok();
    }

    #[test]
    fn a_copy_never_uses_the_real_cache_however_it_is_spelled() {
        let h = home("a_copy_never");
        let real = h.join("Library/Caches/claude-code-manager");
        for dir in [real.clone(), real.join("sub"), h.join("Library/Caches/./claude-code-manager"), h.join("Library/Caches")] {
            assert_eq!(resolve(Mode::Agent, Some(dir.clone()), None, Some(h.clone())), None, "{}", dir.display());
            assert_eq!(resolve(Mode::Guided, Some(dir.clone()), None, Some(h.clone())), None, "{}", dir.display());
        }
        std::fs::remove_dir_all(&h).ok();
    }

    #[test]
    fn a_copy_takes_its_sandbox_dir() {
        let h = home("a_copy_takes");
        let sandbox = h.join("ccm-agent/cache");
        assert_eq!(resolve(Mode::Agent, Some(sandbox.clone()), None, Some(h.clone())), Some(sandbox.clone()));
        assert_eq!(resolve(Mode::Guided, Some(sandbox.clone()), None, Some(h.clone())), Some(sandbox));
        std::fs::remove_dir_all(&h).ok();
    }
}
