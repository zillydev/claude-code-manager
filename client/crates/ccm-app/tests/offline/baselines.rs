//! Rows that set text of two sizes side by side keep it on one line (Rune's `items_baseline`), read from `--tree`'s
//! `baseline`s through the real binary: each Details fact's label on its value, each waiting card option's number on its
//! label, and an API error's time on its text.

use std::path::Path;

use serde_json::Value;

use crate::support::fixtures::{FIXTURES, NOW_MS, iso};
use crate::support::{Job, Replay, Run, Seed, TALL, Who, render};

/// The question and the server error play on `inbox/dark`, whose row the scripts tap.
const ASKED: Seed<'static> = Seed::FIXTURES.plays(&[(Who::Fixture(DARK), question)]);
const FAILED: Seed<'static> = Seed::FIXTURES.plays(&[(Who::Fixture(DARK), server_error)]);
const DARK: &str = "inbox/dark";
/// What a Claude CLI prints when its turn ends.
const RESULT: &str = "\"type\":\"result\"";

/// `run`'s baselines of `a` and `b` under `scope`, which must be within half a point of each other.
fn level(run: &Run, scope: &str, a: &str, b: &str, why: &str) {
    let at = |key| run.tree.baseline_in(scope, key).unwrap_or_else(|| panic!("{scope}: no baseline for {key}"));
    let (a_at, b_at) = (at(a), at(b));
    assert!((a_at - b_at).abs() < 0.5, "{scope}: {a} sits at {a_at}, {b} at {b_at}: {why}");
}

/// `script` on `seed` in the tall window, drawn and read at its mark `at`.
fn shot_at<'a>(name: &'a str, seed: Seed<'a>, script: &'a str, at: &'a str) -> Job<'a> {
    Job { at: Some(at), ..Job::shot(name, seed, script, Some(TALL)) }
}

/// Each Details fact's value, keyed as the popover keys the text on its first line.
const FACT_VALUES: [(&str, &str); 7] = [
    ("session", "details-session"),
    ("cwd", "details-cwd"),
    ("branch", "details-branch"),
    ("model", "model-0"),
    ("context", "details-context"),
    ("lifetime", "details-lifetime"),
    ("duration", "details-duration"),
];

#[test]
fn every_details_label_sits_on_its_values_first_baseline() {
    let run = render(&Job::walk_tall("details-open", Seed::FIXTURES, "details-open.json"));
    assert!(run.tree.has("details"), "the Details popover opened");
    let shown: Vec<_> = FACT_VALUES.iter().filter(|(label, _)| run.tree.has(&format!("fact-{label}"))).collect();
    assert!(shown.len() >= 4 && shown[0].0 == "session", "the id and the transcript's stats show: {shown:?}");
    for (label, value) in shown {
        let why =
            "`fact` keeps the row `items_baseline`, so a taller value (the id beside its `copy`) cannot push its text off the label's line";
        level(&run, &format!("fact-{label}"), "label", value, why);
    }
}

#[test]
fn every_card_options_number_sits_on_its_labels_baseline() {
    let run = render(&shot_at("chat-card", ASKED, "chat-card.json", "card"));
    let options: Vec<String> = (0..).map(|i| format!("card-option-{i}")).take_while(|key| run.tree.has(key)).collect();
    assert!(options.len() >= 2, "the question's card lists its options: {options:?}");
    for option in &options {
        level(
            &run,
            option,
            "number",
            "label",
            "`option_row` is `items_baseline`, so the small tabular figure shares the bigger label's line",
        );
    }
}

#[test]
fn an_api_errors_time_sits_on_its_texts_baseline() {
    let run = render(&shot_at("chat-api-error", FAILED, "chat-api-error.json", "error"));
    level(&run, "api-error", "time", "text", "`api_error`'s row is `items_baseline`, so the small time shares the bigger text's line");
}

fn question(_: &Path) -> Replay {
    Replay::new("claude-wire/question")
}

/// `errors-server`'s first turn, which fails with a 500, appending before its result the prompt and the synthetic error
/// line the real CLI writes to the session file (`isApiErrorMessage`), chained on from `inbox/dark`'s last line.
fn server_error(dir: &Path) -> Replay {
    const TRACE: &str = "claude-wire/errors-server";
    let trace = std::fs::read_to_string(Path::new(FIXTURES).join(format!("{TRACE}.jsonl"))).unwrap_or_else(|e| panic!("{TRACE}: {e}"));
    let stored = std::fs::read_to_string(Path::new(FIXTURES).join(format!("store/{DARK}.jsonl"))).unwrap_or_else(|e| panic!("{DARK}: {e}"));
    let message = |v: &Value| v["type"] == "user" || v["type"] == "assistant";
    let last = stored.lines().rev().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(message);
    let last = last.unwrap_or_else(|| panic!("{DARK} has no message line"));
    let cwd = dir.join(last["cwd"].as_str().and_then(|c| c.strip_prefix('/')).unwrap_or_else(|| panic!("{DARK}: no cwd")));
    let printed = trace.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()?["stdout"].as_str().map(str::to_owned));
    let turn = printed.take_while(|s| !s.contains(RESULT)).filter_map(|s| serde_json::from_str::<Value>(&s).ok());
    let mut parent = last["uuid"].clone();
    let mut lines = String::new();
    for v in turn.filter(message) {
        let line = serde_json::json!({
            "parentUuid": parent,
            "isSidechain": false,
            "userType": "external",
            "cwd": cwd.display().to_string(),
            "sessionId": v["session_id"],
            "version": last["version"],
            "type": v["type"],
            "message": v["message"],
            "isApiErrorMessage": v["is_api_error_message"].as_bool().unwrap_or(false),
            "uuid": v["uuid"],
            "timestamp": iso(NOW_MS),
        });
        parent = v["uuid"].clone();
        lines.push_str(&format!("{line}\n"));
    }
    assert!(lines.contains("\"isApiErrorMessage\":true"), "{TRACE}'s first turn prints its API error");
    let file = dir.join("server-error-lines.jsonl");
    std::fs::write(&file, lines).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    Replay::new(TRACE).flags(&["--append", &file.display().to_string(), "--before", RESULT])
}
