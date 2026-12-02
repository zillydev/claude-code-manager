//! Which backend the windows drive: the user's Claude Code sessions, or `FakeBackend` for
//! `--fake-backend` / `--fake-scenario=NAME` runs (headless snapshots and scripts), which touch no disk.

use std::sync::Arc;

use ccm_core::fake::SCENARIOS;
use ccm_core::{Backend, FakeBackend, RealBackend};

pub const FAKE_FLAG: &str = "--fake-backend";
pub const SCENARIO_FLAG: &str = "--fake-scenario";

/// The backend the arguments Rune passed on (`rune::extra_args`) ask for.
pub fn choose(args: &[String]) -> Result<Arc<dyn Backend>, String> {
    if let Some(name) = args.iter().find_map(|a| a.strip_prefix(SCENARIO_FLAG).and_then(|rest| rest.strip_prefix('='))) {
        let backend =
            FakeBackend::scenario(name).ok_or_else(|| format!("no fake scenario {name:?}; there are {}", SCENARIOS.join(", ")))?;
        return Ok(Arc::new(backend));
    }
    if args.iter().any(|a| a == SCENARIO_FLAG) {
        return Err(format!("{SCENARIO_FLAG} takes its scenario as {SCENARIO_FLAG}=NAME ({})", SCENARIOS.join(", ")));
    }
    if args.iter().any(|a| a == FAKE_FLAG) {
        return Ok(Arc::new(FakeBackend::new()));
    }
    // A headless run is a test or a snapshot: it never reads the user's sessions, whatever HOME points at.
    if rune::is_headless() {
        return Err(format!("a headless run needs {FAKE_FLAG} or {SCENARIO_FLAG}=NAME: it never reads the real sessions"));
    }
    let root = RealBackend::default_root().ok_or("no home folder to find ~/.claude in")?;
    Ok(Arc::new(RealBackend::new(root)))
}
