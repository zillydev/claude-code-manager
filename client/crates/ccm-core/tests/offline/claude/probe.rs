//! `claude::probe` over `ccm-replay` playing Claude Code 2.1.332's `initialize` and over CLIs that never answer: what
//! `initialize` says, with no session file, and an error saying why when the CLI fails to start, prints garbage or hangs
//! past the deadline.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ccm_core::claude::probe;
use ccm_core::driver::DriverError;
use ccm_domain::Provider;

use super::driver::sandbox_spec;
use crate::NEVER;

/// Every `*.jsonl` under `dir`, however deep.
fn jsonl_under(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .filter_map(Result::ok)
        .flat_map(|e| if e.path().is_dir() { jsonl_under(&e.path()) } else { vec![e.path()] })
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect()
}

#[test]
fn the_probe_reads_initialize_and_leaves_no_session_file() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let info = probe(&sandbox_spec(dir.path()), NEVER).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((info.provider, info.version.as_deref(), info.session), (Provider::Claude, Some("2.1.332"), None));
    let ids: Vec<&str> = info.models.iter().map(|m| m.id.as_str()).collect();
    assert!(ids.contains(&"default") && ids.contains(&"opus"), "{ids:?}");
    assert!(info.commands.iter().any(|c| c.name == "deep-research"), "the commands come along");
    assert_eq!(jsonl_under(dir.path()), Vec::<PathBuf>::new(), "no session file");
}

#[test]
fn a_probe_of_a_cli_that_fails_to_start_says_why() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mut spec = sandbox_spec(dir.path());
    spec.program_args.extend(["--exit-code", "1", "--before", "\"request_id\":\"rec-1\""].map(String::from));
    let Err(DriverError::Spawn(why)) = probe(&spec, NEVER) else { panic!("a failed start is an error") };
    assert!(why.contains("ccm-replay: exiting 1 on purpose"), "{why}");
}

#[test]
fn a_cli_that_prints_garbage_and_exits_or_never_answers_is_an_error() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let echo = probe(
        &ccm_core::driver::DriverSpec { program: "/bin/echo".into(), program_args: vec!["{not json".into()], ..sandbox_spec(dir.path()) },
        NEVER,
    );
    assert!(matches!(&echo, Err(DriverError::Spawn(why)) if why.contains("ended without answering")), "{echo:?}");

    // cat (the probe's args are the shell's, not its) writes the request back, which is no answer, and waits on stdin.
    let within = Duration::from_millis(300);
    let started = Instant::now();
    let cat = probe(
        &ccm_core::driver::DriverSpec {
            program: "/bin/sh".into(),
            program_args: vec!["-c".into(), "exec cat".into(), "sh".into()],
            ..sandbox_spec(dir.path())
        },
        within,
    );
    assert!(matches!(&cat, Err(DriverError::Spawn(why)) if why.contains("no answer within")), "{cat:?}");
    assert!(started.elapsed() < NEVER, "ended at the deadline, not left running");
}

#[test]
fn the_probe_reads_the_model_an_unpicked_session_runs_on_from_get_settings() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let init = r#"{"type":"control_response","response":{"subtype":"success","request_id":"ccm-probe","response":{"claude_code_version":"2.1.337"}}}"#;
    let settings = r#"{"type":"control_response","response":{"subtype":"success","request_id":"ccm-probe-settings","response":{"applied":{"model":"claude-opus-5-5"}}}}"#;
    // Either answer may come first; the CLI exits on stdin's end.
    for (first, second) in [(init, settings), (settings, init)] {
        let script = format!("printf '%s\\n%s\\n' '{first}' '{second}'; cat >/dev/null");
        let spec = ccm_core::driver::DriverSpec {
            program: "/bin/sh".into(),
            program_args: vec!["-c".into(), script, "sh".into()],
            ..sandbox_spec(dir.path())
        };
        let info = probe(&spec, NEVER).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((info.version.as_deref(), info.default_model.as_deref()), (Some("2.1.337"), Some("claude-opus-5-5")));
    }
}
