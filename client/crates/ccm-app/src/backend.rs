//! Which backend the windows drive: the user's sessions and CLIs (`RealBackend::from_env`); `FakeBackend` for
//! `--fake-backend` / `--fake-scenario=NAME` runs (headless snapshots and scripts), which touch no disk and whose clock
//! moves with the script's virtual time; or, for `--live`, the live suite's run of the real backend on a test's own
//! sandbox (`crate::live`).

use std::sync::Arc;

use ccm_core::fake::SCENARIOS;
use ccm_core::{Backend, FakeBackend, RealBackend};

pub const FAKE_FLAG: &str = "--fake-backend";
pub const SCENARIO_FLAG: &str = "--fake-scenario";
/// Takes no value: the sandbox comes from the environment, and `crate::live` refuses any folder outside a scratch place.
pub const LIVE_FLAG: &str = "--live";

/// The backend the arguments Rune passed on (`rune::extra_args`) ask for.
pub fn choose(args: &[String]) -> Result<Arc<dyn Backend>, String> {
    if args.iter().any(|a| a == LIVE_FLAG) {
        let fake = args.iter().any(|a| a == FAKE_FLAG || a == SCENARIO_FLAG || a.starts_with(&format!("{SCENARIO_FLAG}=")));
        if fake {
            return Err(format!("{LIVE_FLAG} runs the real backend; drop {FAKE_FLAG}/{SCENARIO_FLAG}"));
        }
        return crate::live::live();
    }
    if let Some(name) = args.iter().find_map(|a| a.strip_prefix(SCENARIO_FLAG).and_then(|rest| rest.strip_prefix('='))) {
        let backend =
            FakeBackend::scenario(name).ok_or_else(|| format!("no fake scenario {name:?}; there are {}", SCENARIOS.join(", ")))?;
        return Ok(Arc::new(backend.following_frames()));
    }
    if args.iter().any(|a| a == SCENARIO_FLAG) {
        return Err(format!("{SCENARIO_FLAG} takes its scenario as {SCENARIO_FLAG}=NAME ({})", SCENARIOS.join(", ")));
    }
    if args.iter().any(|a| a == FAKE_FLAG) {
        return Ok(Arc::new(FakeBackend::new().following_frames()));
    }
    // A headless run is a test or a snapshot: it never reads the user's sessions, whatever HOME points at.
    if rune::is_headless() {
        return Err(format!("a headless run needs {FAKE_FLAG} or {SCENARIO_FLAG}=NAME: it never reads the real sessions"));
    }
    Ok(Arc::new(RealBackend::from_env()?))
}

#[cfg(test)]
mod tests {
    use super::{LIVE_FLAG, choose};

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|a| (*a).to_owned()).collect()
    }

    #[test]
    fn a_live_run_takes_no_fake_backend() {
        for fake in [&["--live", "--fake-backend"][..], &["--fake-scenario=idle", "--live"], &["--live", "--fake-scenario"]] {
            let err = choose(&args(fake)).err().unwrap_or_else(|| panic!("{fake:?} chose a backend"));
            assert!(err.starts_with(LIVE_FLAG), "{fake:?}: {err}");
        }
    }

    #[test]
    fn a_live_run_outside_a_headless_realtime_run_is_refused() {
        assert_eq!(choose(&args(&["--live"])).err().as_deref(), Some(crate::live::REALTIME));
    }
}
