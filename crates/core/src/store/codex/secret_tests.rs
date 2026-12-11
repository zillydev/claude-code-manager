//! A `request_user_input` call asking one public and one `isSecret` question, cut from a Codex 0.175.0 rollout that
//! holds both answers in clear (`testdata/codex/secret/`): every reader shows the public answer and redacts the secret.

use serde_json::{json, Value};
use uuid::Uuid;

use super::secret::{redact, REDACTED};
use super::testkit::Root;
use super::transcript::open;
use super::*;
use crate::store::{self, MessageFilters, SearchFile};

const THREAD: &str = "01a26651-3080-7760-89c3-36c526262ecb";
const SECRET: &str = "SYNTHETIC_ANSWER_47";
const OUTPUT: &str = r#"{"answers":{"language":{"answers":["Rust"]},"private":{"answers":["SYNTHETIC_ANSWER_47"]}}}"#;
const REDACTED_OUTPUT: &str = r#"{"answers":{"language":{"answers":["Rust"]},"private":{"answers":["[redacted]"]}}}"#;

/// The rollout's lines, each rewritten by `edit`, written back.
fn edited(root: &Root, edit: impl Fn(&str) -> String) -> PathBuf {
    let path = root.rollout(THREAD);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.lines().map(edit).collect::<Vec<_>>().join("\n") + "\n").unwrap();
    path
}

/// The `request_user_input` call's result as read, `None` while it waits for one.
fn answered(path: &Path) -> Option<String> {
    let r = read(path).unwrap();
    let call = r.doc.model_calls().find(|c| c.name == "request_user_input").expect("the question call");
    call.result.as_ref().map(|r| r.text.clone())
}

fn questions(secret: Value) -> Value {
    json!({ "questions": [{ "id": "language", "isSecret": false }, { "id": "private", "isSecret": secret }] })
}

#[test]
fn the_secret_answer_reads_redacted_and_the_public_one_beside_it_as_given() {
    let root = Root::of(&["secret"]);
    let path = root.rollout(THREAD);
    let quoted = serde_json::to_string(OUTPUT).unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains(&quoted), "the rollout holds both answers in clear");
    assert_eq!(answered(&path).as_deref(), Some(REDACTED_OUTPUT));

    let drawn = serde_json::to_string(&open(&path, String::new(), true).unwrap().turns).unwrap();
    assert!(!drawn.contains(SECRET), "the transcript draws no secret: {drawn}");
    assert!(drawn.contains(r#"\"language\":{\"answers\":[\"Rust\"]}"#), "the public answer is drawn: {drawn}");

    let sf = SearchFile { path: path.clone(), session_id: Uuid::parse_str(THREAD).unwrap(), only_uuids: None };
    let find = |text: &str| store::search_messages(std::slice::from_ref(&sf), &MessageFilters { text: text.into(), limit: 10, ..MessageFilters::default() }).0;
    assert!(find(&SECRET.to_lowercase()).is_empty(), "the app's find never matches the secret");
}

#[test]
fn an_output_the_secret_answers_cannot_be_found_in_is_redacted_whole() {
    let partial = &OUTPUT[..OUTPUT.len() - 12];
    let malformed = [
        format!("The user answered {SECRET}"),
        partial.to_string(),
        json!({ "answers": { "private": SECRET } }).to_string(),
        json!({ "answers": { "private": { "answers": SECRET } } }).to_string(),
        json!({ "private": { "answers": [SECRET] } }).to_string(),
    ];
    for output in malformed {
        assert_eq!(redact(&questions(json!(true)), output.clone()), REDACTED, "{output}");
    }
    let no_id = json!({ "questions": [{ "isSecret": true }] });
    assert_eq!(redact(&no_id, OUTPUT.to_string()), REDACTED, "a secret question without an id");

    let root = Root::of(&["secret"]);
    let quoted = serde_json::to_string(OUTPUT).unwrap();
    let path = edited(&root, |l| l.replace(&quoted, &serde_json::to_string(partial).unwrap()));
    assert_eq!(answered(&path).as_deref(), Some(REDACTED), "a truncated output in the rollout");
}

#[test]
fn only_the_secret_entry_changes_and_a_note_beside_its_answers_goes_with_them() {
    let output = json!({ "answers": { "language": { "answers": ["Rust", "Go"] }, "private": { "answers": [SECRET, "again"], "note": SECRET } } });
    let want = json!({ "answers": { "language": { "answers": ["Rust", "Go"] }, "private": { "answers": [REDACTED, REDACTED] } } });
    assert_eq!(serde_json::from_str::<Value>(&redact(&questions(json!(true)), output.to_string())).unwrap(), want);
    let unanswered = json!({ "answers": { "language": { "answers": ["Rust"] } } }).to_string();
    assert_eq!(redact(&questions(json!(true)), unanswered.clone()), unanswered, "a secret question left unanswered");
    assert_eq!(redact(&questions(json!("yes")), OUTPUT.to_string()), REDACTED_OUTPUT, "any flag but false counts");
    assert_eq!(redact(&json!({ "questions": [{ "id": "private", "is_secret": true }] }), OUTPUT.to_string()), REDACTED_OUTPUT);
}

#[test]
fn an_output_with_no_secret_question_reads_exactly_as_written() {
    for flag in [json!(false), Value::Null] {
        assert_eq!(redact(&questions(flag), OUTPUT.to_string()), OUTPUT);
    }
    let root = Root::of(&["secret"]);
    let path = edited(&root, |l| l.replace(r#"\"isSecret\":true"#, r#"\"isSecret\":false"#));
    assert_eq!(answered(&path).as_deref(), Some(OUTPUT));
}

/// The app's tail reads the rollout whole as it grows: the call is on disk before its output, and an output whose
/// call is not in what is read (a fork's or an agent's copied history) is never shown.
#[test]
fn a_rollout_read_as_it_grows_or_cut_from_its_call_never_shows_the_secret() {
    let root = Root::of(&["secret"]);
    let path = root.rollout(THREAD);
    let full = std::fs::read_to_string(&path).unwrap();
    let at = full.find(r#""type":"function_call_output""#).unwrap();
    let before = &full[..full[..at].rfind('\n').unwrap() + 1];
    std::fs::write(&path, before).unwrap();
    assert_eq!(answered(&path), None, "asked, not yet answered");
    std::fs::write(&path, &full).unwrap();
    assert_eq!(answered(&path).as_deref(), Some(REDACTED_OUTPUT));

    let below_output = read_until(&path, 12).unwrap();
    assert!(below_output.doc.model_calls().all(|c| c.result.is_none()));
    let path = edited(&root, |l| if l.contains(r#""type":"function_call","#) { String::new() } else { l.to_string() });
    let drawn = serde_json::to_string(&open(&path, String::new(), false).unwrap().turns).unwrap();
    assert!(!drawn.contains(SECRET), "an output without its call: {drawn}");
}
