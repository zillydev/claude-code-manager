//! Which backend the windows drive: the user's sessions and CLIs (`RealBackend::from_env`); for any other headless run
//! (snapshots and scripts), the real backend on the folders the test laid out (`crate::sandbox`); and for `--live`, the
//! live suite's run on a test's own sandbox (`crate::live`).

use std::sync::Arc;

use ccm_core::RealBackend;

/// Takes no value: the sandbox comes from the environment, and `crate::live` refuses any folder outside a scratch place.
pub const LIVE_FLAG: &str = "--live";

/// The backend the arguments Rune passed on (`rune::extra_args`) ask for.
pub fn choose(args: &[String]) -> Result<Arc<RealBackend>, String> {
    if args.iter().any(|a| a == LIVE_FLAG) {
        return crate::live::live();
    }
    // A headless run is a test or a snapshot: it reads only the folders it was given, never the user's sessions.
    if rune::is_headless() {
        return crate::sandbox::sandboxed();
    }
    Ok(Arc::new(RealBackend::from_env()?))
}

#[cfg(test)]
mod tests {
    use super::choose;

    #[test]
    fn a_live_run_outside_a_headless_realtime_run_is_refused() {
        assert_eq!(choose(&["--live".to_owned()]).err().as_deref(), Some(crate::live::REALTIME));
    }
}
