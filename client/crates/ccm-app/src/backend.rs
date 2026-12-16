//! Interactive launches connect to the bundled helper and configured SSH machines. Test and live roots stay inside their sandbox.
use ccm_core::Backend;
use std::sync::Arc;

/// Takes no value: the sandbox comes from the environment, and `crate::live` refuses any folder outside a scratch place.
pub const LIVE_FLAG: &str = "--live";

/// The backend the arguments Rune passed on (`rune::extra_args`) ask for.
pub fn choose(args: &[String]) -> Result<Arc<dyn Backend>, String> {
    if args.iter().any(|a| a == LIVE_FLAG) {
        return Ok(crate::live::live()?);
    }
    // A headless run is a test or a snapshot: it reads only the folders it was given, never the user's sessions.
    if rune::is_headless() {
        return Ok(crate::sandbox::sandboxed()?);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let helper = crate::local::helper(&exe, cfg!(debug_assertions))?;
    let cache = ccm_core::real::RealConfig::device_cache_dir().ok_or("could not resolve the device cache directory")?;
    Ok(Arc::new(crate::local::attach(helper, cache, Default::default())?))
}

#[cfg(test)]
mod tests {
    use super::choose;

    #[test]
    fn a_live_run_outside_a_headless_realtime_run_is_refused() {
        assert_eq!(choose(&["--live".to_owned()]).err().as_deref(), Some(crate::live::REALTIME));
    }

    #[test]
    fn release_requires_the_sibling_helper_and_development_can_use_path() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let exe = dir.path().join("ccm-app");
        assert!(crate::local::helper(&exe, false).is_err());
        let fallback = crate::local::helper(&exe, true).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(fallback.get_program(), "ccm");
    }
}
