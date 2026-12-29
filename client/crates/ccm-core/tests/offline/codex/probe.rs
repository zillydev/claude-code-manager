//! `codex::probe` over a recorded `initialize` and `model/list` (codex-cli 0.175.0): its models in the CLI's order with
//! their levels and default level, its version and default model, under the spec's `CODEX_HOME`, with no thread or
//! turn; a CLI that never answers, or one that exits, as errors.

use std::time::Duration;

use ccm_core::claude::SKIP_PERMISSIONS_ENV;
use ccm_core::codex::probe;
use ccm_core::driver::{DriverError, DriverSpec};
use ccm_domain::Provider;

use crate::NEVER;
use crate::cli::{codex_kept, codex_replay, codex_trace, path, script};

fn spec(dir: &std::path::Path, program: std::path::PathBuf) -> DriverSpec {
    DriverSpec {
        session: crate::sid("0b7c3c2e-6f1a-4d4e-9c39-1f0e5b2a7d10"),
        cwd: dir.to_path_buf(),
        moved: false,
        resume: false,
        program,
        program_args: Vec::new(),
        env: vec![("CODEX_HOME".into(), dir.join("codex").display().to_string())],
        env_remove: Vec::new(),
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

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"))
}

#[test]
fn model_list_names_every_listed_model_with_its_levels_and_default() {
    let dir = dir();
    let codex = codex_replay(&dir.path().join("codex-cli"), &codex_trace("model-list-0.175.0"), &[Vec::new()]);
    let info = probe(&spec(dir.path(), codex.clone()), NEVER).unwrap_or_else(|e| panic!("{e}"));
    codex_kept(&codex, 1);
    assert_eq!(
        (info.provider, info.version.as_deref(), info.default_model.as_deref()),
        (Provider::Codex, Some("0.175.0"), Some("gpt-6.2-sol"))
    );
    let rows: Vec<(&str, &str, usize, Option<&str>)> =
        info.models.iter().map(|m| (m.id.as_str(), m.label.as_str(), m.efforts.len(), m.default_effort.as_deref())).collect();
    assert_eq!(
        rows,
        [
            ("gpt-6.2-sol", "GPT-6.2-Sol", 6, Some("low")),
            ("gpt-6.2-astra", "GPT-6.2-Astra", 6, Some("low")),
            ("gpt-6.1-terra", "GPT-6.1 Terra", 6, Some("low")),
            ("gpt-6.1-sol", "GPT-6.1-Sol", 6, Some("low")),
            ("gpt-6-astra", "GPT-6-Astra", 6, Some("medium")),
            ("gpt-6-sol", "GPT-6-Sol", 6, Some("medium")),
            ("gpt-6-luna", "GPT-6-Luna", 5, Some("medium")),
            ("gpt-5.6-luna", "GPT-5.6-Luna", 5, Some("medium")),
        ]
    );
    assert_eq!(info.models[0].efforts, ["low", "medium", "high", "xhigh", "max", "ultra"]);
    assert_eq!(info.models[0].description.as_deref(), Some("Fast, go-to model for coding and everyday work."));
    assert!(info.models.iter().all(|m| m.resolved.is_none()), "nothing resolves");
    let read = |ext: &str| std::fs::read_to_string(codex.with_extension(ext)).unwrap_or_default().trim().to_owned();
    assert_eq!(read("argv"), "app-server --stdio");
    assert_eq!(read("home"), dir.path().join("codex").display().to_string());
}

#[test]
fn a_codex_that_never_answers_or_exits_is_an_error() {
    let dir = dir();
    let silent = script(&dir.path().join("silent"), "cat > /dev/null");
    let err = probe(&spec(dir.path(), silent), Duration::from_millis(200));
    assert!(matches!(&err, Err(DriverError::Spawn(why)) if why.contains("no answer within")), "{err:?}");
    let gone = script(&dir.path().join("gone"), "echo 'Error: not signed in' >&2; exit 1");
    let err = probe(&spec(dir.path(), gone), NEVER);
    assert!(matches!(&err, Err(DriverError::Spawn(why)) if why.contains("not signed in")), "{err:?}");
}

#[test]
fn the_claude_bypass_flag_never_reaches_codex() {
    let dir = dir();
    let codex = codex_replay(&dir.path().join("codex-cli"), &codex_trace("model-list-0.175.0"), &[Vec::new()]);
    let env = dir.path().join("env");
    let mut spec = spec(dir.path(), "/bin/sh".into());
    spec.program_args = vec!["-c".into(), format!("env > '{}'; exec \"$0\" \"$@\"", env.display()), path(&codex)];
    spec.env.push((SKIP_PERMISSIONS_ENV.into(), "1".into()));
    probe(&spec, NEVER).unwrap_or_else(|e| panic!("{e}"));
    codex_kept(&codex, 1);
    let seen = std::fs::read_to_string(&env).unwrap_or_else(|e| panic!("{e}"));
    assert!(seen.contains("CODEX_HOME=") && !seen.contains(SKIP_PERMISSIONS_ENV), "{seen}");
}
