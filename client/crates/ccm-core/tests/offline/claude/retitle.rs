//! `claude::regenerate_title` over stand-in CLIs answering as Claude Code 2.1.340 did: a hostless run (no session id,
//! `--no-session-persistence`) sent `initialize` and `generate_session_title` with `persist: false`, the title it
//! answers, and each way it can fail said as its `TitleFailure` (null answers, a refusal, a sign-in missing, a CLI that
//! hangs, ends unanswered or is not there).

use std::path::Path;
use std::time::{Duration, Instant};

use ccm_core::claude::regenerate_title;
use ccm_core::driver::DriverSpec;
use ccm_domain::backend::TitleFailure;
use serde_json::{Value, json};

use super::driver::sandbox_spec;
use crate::NEVER;

const DESCRIPTION: &str = "Opening request: Fix the flaky open snapshot wait\n\nLatest reply: The wait now polls the view.";
const SIGNED_IN: &str = r#"{"subscriptionType":"Claude Max","apiProvider":"firstParty"}"#;
const SIGNED_OUT: &str = r#"{"tokenSource":"none","apiProvider":"firstParty"}"#;

fn init(account: &str) -> String {
    format!(
        r#"{{"type":"control_response","response":{{"subtype":"success","request_id":"ccm-title-init","response":{{"claude_code_version":"2.1.340","account":{account}}}}}}}"#
    )
}

fn titled(title: Value) -> String {
    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "ccm-title", "response": { "title": title } } })
        .to_string()
}

fn refused(error: &str) -> String {
    json!({ "type": "control_response", "response": { "subtype": "error", "request_id": "ccm-title", "error": error } }).to_string()
}

/// A stand-in that keeps its args and the two lines it reads in `dir`, then prints `answers` and waits for stdin's end.
fn stand_in(dir: &Path, answers: &[String]) -> DriverSpec {
    let printed: String = answers.iter().map(|a| format!(" '{a}'")).collect();
    let (args, read) = (dir.join("args.txt").display().to_string(), dir.join("stdin.txt").display().to_string());
    let body = format!(
        "printf '%s\\n' \"$@\" > '{args}'; IFS= read -r a; IFS= read -r b; printf '%s\\n%s\\n' \"$a\" \"$b\" > '{read}'; \
         printf '%s\\n'{printed}; cat >/dev/null"
    );
    DriverSpec { program: "/bin/sh".into(), program_args: vec!["-c".into(), body, "sh".into()], ..sandbox_spec(dir) }
}

fn ask(dir: &Path, answers: &[String]) -> Result<String, TitleFailure> {
    regenerate_title(&stand_in(dir, answers), DESCRIPTION, NEVER)
}

#[test]
fn a_hostless_run_sent_persist_false_answers_the_title() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let got = ask(dir.path(), &[init(SIGNED_IN), titled(json!("  Session row title regeneration "))]);
    assert_eq!(got, Ok("Session row title regeneration".to_owned()));

    let args = std::fs::read_to_string(dir.path().join("args.txt")).unwrap_or_default();
    let args: Vec<&str> = args.lines().collect();
    assert!(args.contains(&"--no-session-persistence") && args.contains(&"-p"), "{args:?}");
    assert!(!args.iter().any(|a| matches!(*a, "--session-id" | "--resume" | "--model")), "no session and no model: {args:?}");
    let read = std::fs::read_to_string(dir.path().join("stdin.txt")).unwrap_or_default();
    let lines: Vec<Value> = read.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}"))).collect();
    assert_eq!(lines.first().map(|l| l["request"]["subtype"].clone()), Some(json!("initialize")));
    assert_eq!(
        lines.get(1).map(|l| l["request"].clone()),
        Some(json!({ "subtype": "generate_session_title", "description": DESCRIPTION, "persist": false }))
    );
}

#[test]
fn a_null_title_is_no_title_signed_in_too_short_for_a_short_description_and_signed_out_without_a_sign_in() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let none = Err(TitleFailure::Failed("Claude returned no title".into()));
    // Signed in, Claude answers null for a failed API call (401, 429, 529) as for a short description.
    assert_eq!(ask(dir.path(), &[init(SIGNED_IN), titled(Value::Null)]), none);
    assert_eq!(ask(dir.path(), &[titled(json!(" ")), init(SIGNED_IN)]), none, "a blank title");
    let short = regenerate_title(&stand_in(dir.path(), &[init(SIGNED_IN), titled(Value::Null)]), "fix it", NEVER);
    assert_eq!(short, Err(TitleFailure::TooShort), "under 10 characters");
    assert_eq!(ask(dir.path(), &[init(SIGNED_OUT), titled(Value::Null)]), Err(TitleFailure::SignedOut));
    assert_eq!(ask(dir.path(), &[titled(Value::Null), init(SIGNED_OUT)]), Err(TitleFailure::SignedOut), "the title answered first");
    let keyed = init(r#"{"tokenSource":"none","apiKeySource":"ANTHROPIC_API_KEY"}"#);
    assert_eq!(ask(dir.path(), &[keyed, titled(Value::Null)]), none, "an API key signs in");
}

#[test]
fn a_refusal_says_why_and_a_sign_in_refusal_reads_as_signed_out() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let got = ask(dir.path(), &[init(SIGNED_IN), refused("Unsupported control request subtype: generate_session_title")]);
    assert_eq!(got, Err(TitleFailure::Failed("Unsupported control request subtype: generate_session_title".into())));
    assert_eq!(ask(dir.path(), &[init(SIGNED_IN), refused("")]), Err(TitleFailure::Failed("Claude refused".into())));
    let got = ask(dir.path(), &[init(SIGNED_IN), refused("Not logged in · Please run /login")]);
    assert_eq!(got, Err(TitleFailure::SignedOut));
}

#[test]
fn a_cli_that_hangs_ends_unanswered_or_is_missing_says_so() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let within = Duration::from_millis(300);
    let started = Instant::now();
    let hang = DriverSpec {
        program: "/bin/sh".into(),
        program_args: vec!["-c".into(), "cat >/dev/null".into(), "sh".into()],
        ..sandbox_spec(dir.path())
    };
    assert_eq!(regenerate_title(&hang, DESCRIPTION, within), Err(TitleFailure::TimedOut));
    assert!(started.elapsed() < NEVER, "ended at the deadline, not left running");

    let ended = DriverSpec {
        program: "/bin/sh".into(),
        program_args: vec!["-c".into(), "echo 'Error: no such account' >&2; exit 1".into(), "sh".into()],
        ..sandbox_spec(dir.path())
    };
    let got = regenerate_title(&ended, DESCRIPTION, NEVER);
    assert!(matches!(&got, Err(TitleFailure::Failed(why)) if why.contains("Error: no such account")), "{got:?}");

    let missing = DriverSpec { program: dir.path().join("no-claude"), program_args: Vec::new(), ..sandbox_spec(dir.path()) };
    assert_eq!(regenerate_title(&missing, DESCRIPTION, NEVER), Err(TitleFailure::Missing));
}

#[test]
fn an_installed_claude_whose_own_folder_is_not_made_yet_still_answers() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let unmade =
        DriverSpec { cwd: dir.path().join("never-ran/.claude"), ..stand_in(dir.path(), &[init(SIGNED_IN), titled(json!("Named"))]) };
    assert_eq!(regenerate_title(&unmade, DESCRIPTION, NEVER), Ok("Named".to_owned()), "not reported as missing");
    let probed = ccm_core::claude::probe(&DriverSpec { cwd: dir.path().join("never-ran/.claude"), ..sandbox_spec(dir.path()) }, NEVER);
    assert!(probed.is_ok(), "the probe runs there too: {probed:?}");
}

#[test]
fn every_failure_reads_as_one_short_line() {
    let long = TitleFailure::Failed(format!("it ended without answering:\n{}", "x".repeat(200)));
    assert!(long.why().chars().count() <= 80 && !long.why().contains('\n'));
    let says: Vec<String> = [TitleFailure::TooShort, TitleFailure::Missing, TitleFailure::SignedOut, TitleFailure::TimedOut]
        .iter()
        .map(TitleFailure::why)
        .collect();
    assert_eq!(says, ["not enough conversation to name", "Claude Code is not installed", "Claude Code is signed out", "timed out"]);
}
