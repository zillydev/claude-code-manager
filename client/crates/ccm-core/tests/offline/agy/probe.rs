//! `agy::probe` over what `agy models` printed on agy 1.5.23 (1.5.27 prints the same) and `agy::parse_models` over it:
//! one row per model a session can be set to, with no host flags and no conversation; a signed-out agy, garbage and a
//! hang as errors.

use std::path::Path;
use std::time::Duration;

use ccm_core::agy::{parse_models, probe};
use ccm_core::driver::{DriverError, DriverSpec};
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatEvent, ChatInfo};

use super::replay::replay;
use super::{Run, spec};
use crate::NEVER;
use crate::cli::agy_models;

fn home() -> tempfile::TempDir {
    tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"))
}

fn ids(info: &ChatInfo) -> Vec<String> {
    info.models.iter().map(|m| m.id.clone()).collect()
}

/// A `/bin/sh` agy whose `models` prints `out`, its argv kept in `HOME/argv`.
fn models(home: &Path, out: &str) -> DriverSpec {
    let script = format!("echo \"$@\" > \"$HOME/argv\"; echo 'Fetching available models...' >&2; {out}");
    DriverSpec { program: "/bin/sh".into(), program_args: vec!["-c".into(), script, "agy".into()], ..spec(home, false) }
}

fn recorded(home: &Path) -> DriverSpec {
    models(home, &format!("cat '{}'", agy_models()))
}

#[test]
fn agy_models_lists_the_ids_session_new_reports() {
    let home = home();
    let probed = probe(&recorded(home.path()), NEVER).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((probed.provider, &probed.version, probed.modes.len(), probed.session.clone()), (Provider::Agy, &None, 0, None));
    let neon = probed.models.iter().find(|m| m.id == "gemini-4-neon");
    assert_eq!(neon.map(|m| (m.label.as_str(), m.efforts.join(" "))), Some(("Gemini 4 Neon", "low medium high xhigh".into())));
    assert_eq!(probed.models.len(), 8, "an id per thinking level collapses into its model: {:#?}", probed.models);
    let conversations = home.path().join(".gemini/antigravity-cli/conversations");
    assert!(!conversations.exists(), "asking opens no conversation");

    let mut run = Run::start_with(home, false);
    let ChatEvent::Info { info } = run.until("session/new's info", |e| matches!(e, ChatEvent::Info { .. })) else { panic!() };
    assert_eq!(ids(&probed), ids(&info), "a pick from the probe is a model `session/set_config_option` takes");
    run.close();
}

#[test]
fn the_probe_runs_models_with_no_host_flags() {
    let home = home();
    probe(&recorded(home.path()), NEVER).unwrap_or_else(|e| panic!("{e}"));
    let argv = std::fs::read_to_string(home.path().join("argv")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(argv.trim(), "models");
}

#[test]
fn a_signed_out_agy_says_so() {
    let home = home();
    let signed_out = models(home.path(), "echo 'Please sign in to view available models'");
    let Err(DriverError::Spawn(why)) = probe(&signed_out, NEVER) else { panic!("signed out lists nothing") };
    assert!(why.ends_with("Antigravity is signed out"), "{why}");
    assert_eq!(parse_models("Please sign in to view available models\n"), Err("Antigravity is signed out".into()));
}

#[test]
fn garbage_and_a_hang_are_errors() {
    let home = home();
    let echo = DriverSpec { program: "/bin/echo".into(), program_args: vec!["no tabs here".into()], ..spec(home.path(), false) };
    let Err(DriverError::Spawn(why)) = probe(&echo, NEVER) else { panic!("garbage lists nothing") };
    assert!(why.ends_with("`agy models` listed no models: no tabs here models"), "{why}");

    let hang = DriverSpec {
        program: "/bin/sh".into(),
        program_args: vec!["-c".into(), "exec tail -f /dev/null".into()],
        ..spec(home.path(), false)
    };
    let Err(DriverError::Spawn(why)) = probe(&hang, Duration::from_millis(300)) else { panic!("a hang is ended") };
    assert!(why.contains("no answer within"), "{why}");
}

#[test]
fn parse_models_reads_agy_1_5_23_as_session_new_lists_it() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/agy-wire/models-1.5.23.txt");
    let out = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let models = parse_models(&out).unwrap_or_else(|e| panic!("{e}"));
    let run = replay("acp-session.jsonl", "a", false);
    let Some(ChatEvent::Info { info }) = run.events.iter().find(|e| matches!(e, ChatEvent::Info { .. })) else { panic!("no Info") };
    assert_eq!(models, info.models, "the same ids and names session/new offers");
    assert_eq!(parse_models("Fetching available models...\n"), Err("`agy models` listed no models: Fetching available models...".into()));
}
