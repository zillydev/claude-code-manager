//! The title ccm asks Claude for: `claude -p` never writes an `ai-title` itself, so while a session's file holds no
//! title, ccm asks with `generate_session_title` and the session's first prompt (its file's, else this host's) as soon
//! as Claude starts a typed prompt, and once a model turn ends, until Claude names it; a titled session never asks.

use std::path::{Path, PathBuf};

use ccm_core::claude::{Translator, title_hint};
use ccm_core::driver::{DriverInput, DriverSpec, Placement, TitleHint};
use ccm_domain::backend::chat::{ChatEvent, PromptId};
use serde_json::{Value, json};

use super::driver::Host;
use super::parsed;
use crate::cli::{asked, logged_until, path};
use crate::{ended, sid};

const PROMPT: &str = "Fix the flaky login test in auth_test.rs";

/// The hint of a session whose file has no title and no prompt yet, as a new session's is.
const NEW: Option<TitleHint> = Some(TitleHint { first_prompt: None, asker: None });

/// A translator past the init burst, so a prompt goes straight out and the next ask is `ccm-3`; `title` as the driver
/// passes its spec's.
fn ready(title: Option<TitleHint>) -> Translator {
    let t = Translator::new(&sid("8f0c6a52-3a8e-4f43-9d2b-6c1e2f3a4b5c"), None);
    let mut t = match title {
        Some(hint) => t.titles_session(hint.first_prompt),
        None => t,
    };
    t.start();
    t.feed(&answer("ccm-1", json!({})), 0);
    t.feed(&answer("ccm-2", json!({})), 0);
    t
}

fn answer(id: &str, body: Value) -> String {
    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": body } }).to_string()
}

fn prompt(t: &mut Translator, id: &str, text: &str) {
    let input = DriverInput::Prompt { prompt: PromptId(id.into()), text: text.into(), images: Vec::new(), place: Placement::Turn };
    let lines = t.input(input).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(lines.len(), 1, "ready: the prompt goes straight out: {lines:?}");
}

/// The turn's `result`, as 2.1.336 writes it for `ids`; the asks it wrote back.
fn end(t: &mut Translator, ids: &[&str], num_turns: u64, is_error: bool) -> Vec<Value> {
    let result = json!({ "type": "result", "subtype": if is_error { "error_during_execution" } else { "success" },
        "is_error": is_error, "num_turns": num_turns, "user_message_uuid": ids.last(), "user_message_uuids": ids });
    t.feed(&result.to_string(), 0).replies.iter().map(|l| parsed(l)).collect()
}

fn ask(description: &str) -> Value {
    json!({ "subtype": "generate_session_title", "description": description, "persist": true })
}

/// Claude's answer to the ask `asked`: only a title is heard of, as the name Claude keeps (no `Refused`).
fn answered(t: &mut Translator, asked: &Value, response: Value) {
    let id = asked["request_id"].as_str().unwrap_or_default();
    let title = response["title"].as_str().map(str::trim).filter(|t| !t.is_empty());
    let named: Vec<ChatEvent> = title.map(|t| ChatEvent::Named { name: t.to_owned() }).into_iter().collect();
    let fed = t.feed(
        &json!({ "type": "control_response", "response": { "request_id": id, "subtype": "success", "response": response } }).to_string(),
        0,
    );
    assert_eq!((fed.events, fed.replies), (named, Vec::new()), "the answer to {asked}");
}

fn refused(t: &mut Translator, asked: &Value, error: &str) {
    let id = asked["request_id"].as_str().unwrap_or_default();
    let fed =
        t.feed(&json!({ "type": "control_response", "response": { "request_id": id, "subtype": "error", "error": error } }).to_string(), 0);
    assert_eq!((fed.events, fed.replies), (Vec::new(), Vec::new()), "a refused ask is quiet");
}

#[test]
fn a_new_session_asks_claude_for_its_title_once_its_first_model_turn_ends() {
    let mut t = ready(NEW);
    prompt(&mut t, "p1", PROMPT);
    let asks = end(&mut t, &["p1"], 1, false);
    assert_eq!(asks.len(), 1, "{asks:?}");
    assert_eq!((&asks[0]["type"], &asks[0]["request_id"], &asks[0]["request"]), (&json!("control_request"), &json!("ccm-3"), &ask(PROMPT)));
    answered(&mut t, &asks[0], json!({ "title": "Flaky login test" }));
    prompt(&mut t, "p2", "And now the signup test too, please");
    assert_eq!(end(&mut t, &["p2"], 1, false), Vec::<Value>::new(), "a named session never asks again");
}

#[test]
fn an_interrupted_first_turn_names_the_session_by_its_own_prompt() {
    let mut t = ready(NEW);
    prompt(&mut t, "p1", "/context");
    assert!(end(&mut t, &["p1"], 0, false).is_empty(), "a local command's turn never asks");
    prompt(&mut t, "p2", PROMPT);
    let first = end(&mut t, &["p2"], 2, true);
    assert_eq!(first.iter().map(|a| a["request"].clone()).collect::<Vec<_>>(), [ask(PROMPT)], "the Stop still asks");
    prompt(&mut t, "p3", "actually use the other fixture");
    assert!(end(&mut t, &["p3"], 1, false).is_empty(), "one ask at a time");
    refused(&mut t, &first[0], "Session title request failed with an API error");

    prompt(&mut t, "p4", "and keep the old helper");
    let second = end(&mut t, &["p4"], 1, false);
    assert_eq!(second.iter().map(|a| a["request"].clone()).collect::<Vec<_>>(), [ask(PROMPT)], "a refusal retries the first prompt");
    answered(&mut t, &second[0], json!({ "title": "Flaky login test" }));
    prompt(&mut t, "p5", "Rename the sidebar component");
    assert!(end(&mut t, &["p5"], 1, false).is_empty(), "a named session never asks again");
}

#[test]
fn a_prompt_too_short_to_name_leaves_the_title_to_a_later_prompt_for_three_tries() {
    let mut t = ready(NEW);
    prompt(&mut t, "p1", "hi");
    let first = end(&mut t, &["p1"], 1, false);
    assert_eq!(first.iter().map(|a| a["request"].clone()).collect::<Vec<_>>(), [ask("hi")]);
    answered(&mut t, &first[0], json!({ "title": null }));

    prompt(&mut t, "p2", "Rename the sidebar component");
    let second = end(&mut t, &["p2"], 1, false);
    assert_eq!(second.iter().map(|a| a["request"].clone()).collect::<Vec<_>>(), [ask("Rename the sidebar component")]);
    answered(&mut t, &second[0], json!({ "title": null }));

    prompt(&mut t, "p3", PROMPT);
    let third = end(&mut t, &["p3"], 1, false);
    assert_eq!(third.len(), 1, "a third try: {third:?}");
    answered(&mut t, &third[0], json!({ "title": "  " }));
    prompt(&mut t, "p4", PROMPT);
    assert!(end(&mut t, &["p4"], 1, false).is_empty(), "three answers without a title end the asking");
}

#[test]
fn a_resumed_untitled_session_asks_with_its_files_first_prompt_before_this_hosts() {
    let mut t = ready(Some(TitleHint { first_prompt: Some(PROMPT.into()), asker: None }));
    prompt(&mut t, "p1", "it's selected");
    let first = end(&mut t, &["p1"], 1, false);
    assert_eq!(first.iter().map(|a| a["request"].clone()).collect::<Vec<_>>(), [ask(PROMPT)], "never the late prompt");
    answered(&mut t, &first[0], json!({ "title": null }));
    prompt(&mut t, "p2", "Rename the sidebar component");
    let second = end(&mut t, &["p2"], 1, false);
    assert_eq!(second.iter().map(|a| a["request"].clone()).collect::<Vec<_>>(), [ask("Rename the sidebar component")]);
}

#[test]
fn a_titled_session_never_asks_and_a_long_prompt_is_cut_to_what_claude_reads() {
    let mut t = ready(None);
    prompt(&mut t, "p1", PROMPT);
    assert!(end(&mut t, &["p1"], 1, false).is_empty(), "a titled session keeps what its file holds");

    let mut t = ready(NEW);
    prompt(&mut t, "p1", &"é".repeat(2500));
    let asks = end(&mut t, &["p1"], 1, false);
    assert_eq!(asks[0]["request"]["description"].as_str().map(|d| d.chars().count()), Some(2000));
}

/// A replay of `turn-reply` logging its stdin, `edit` changing the spec last, run through one turn of `PROMPT`; the
/// descriptions of the title asks the driver wrote. A round trip after the turn is logged behind any ask written first.
fn title_asks(edit: impl FnOnce(&mut DriverSpec)) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let log = dir.path().join("stdin.jsonl");
    let mut host = Host::replay_with("turn-reply", &["--log".into(), path(&log)], edit);
    host.send(PROMPT, false);
    host.until("the turn's end", ended);
    host.input(DriverInput::SetEffort { effort: Some("high".into()) });
    let lines = logged_until(&log, "the effort", |l| asked(l, "apply_flag_settings"));
    let asks = lines.iter().filter(|l| asked(l, "generate_session_title"));
    asks.map(|l| l["request"]["description"].as_str().unwrap_or_default().to_owned()).collect()
}

#[test]
fn a_replayed_turn_asks_claude_for_its_title_once_with_its_first_prompt() {
    assert_eq!(title_asks(|_| {}), [PROMPT]);
}

/// A user line of `text`, with `flags` among its keys.
fn user(text: &str, flags: &Value) -> Value {
    let mut line = json!({ "type": "user", "uuid": uuid::Uuid::new_v4().to_string(), "message": { "role": "user", "content": text },
        "timestamp": "2026-12-05T00:00:00.000Z" });
    if let (Some(line), Some(flags)) = (line.as_object_mut(), flags.as_object()) {
        line.extend(flags.clone());
    }
    line
}

/// An earlier host's lines: what Claude writes before the first prompt, a skill's meta line, a local command, a
/// subagent's prompt, then the first typed prompt, a tool result and a late prompt.
fn untitled() -> Vec<Value> {
    vec![
        json!({ "type": "permission-mode", "permissionMode": "default" }),
        user("Base directory for this skill: /skills/x", &json!({ "isMeta": true })),
        user("<command-name>/model</command-name>\n<command-args>haiku</command-args>", &json!({})),
        user("<local-command-stdout>Set model to haiku</local-command-stdout>", &json!({})),
        user("Summarize the repository layout", &json!({ "isSidechain": true })),
        user("Rename the sidebar component in the app", &json!({})),
        json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": "ok" }] } }),
        user("it's selected", &json!({})),
    ]
}

/// `lines` as `session`'s file under `config`'s `projects/`, where the host manager finds a session to resume.
fn session_file(config: &Path, session: &str, lines: &[Value]) -> PathBuf {
    let folder = config.join("projects/-work");
    std::fs::create_dir_all(&folder).unwrap_or_else(|e| panic!("{e}"));
    let file = folder.join(format!("{session}.jsonl"));
    std::fs::write(&file, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap_or_else(|e| panic!("{e}"));
    file
}

/// Makes `spec` resume a file of `lines` in its sandbox, with the hint the host manager reads from it.
fn resume(spec: &mut DriverSpec, lines: &[Value]) {
    let config = spec.env.iter().find(|(k, _)| k == "CLAUDE_CONFIG_DIR").map(|(_, v)| PathBuf::from(v));
    let file = session_file(&config.unwrap_or_else(|| panic!("a sandbox")), spec.session.as_str(), lines);
    (spec.resume, spec.title) = (true, title_hint(&file));
}

#[test]
fn a_session_files_hint_is_its_first_typed_prompt_until_it_holds_a_title() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let hint = |lines: &[Value]| title_hint(&session_file(dir.path(), "s", lines));
    let first = |p: &str| Some(TitleHint { first_prompt: Some(p.into()), asker: None });
    assert_eq!(hint(&untitled()), first("Rename the sidebar component in the app"));
    assert_eq!(hint(&[user("/context", &json!({})), user("[Request interrupted by user]", &json!({}))]), NEW, "nothing typed");
    assert_eq!(title_hint(&dir.path().join("gone.jsonl")), NEW, "an unreadable file still asks");
    let long = hint(&[user(&"é".repeat(2500), &json!({}))]).and_then(|h| h.first_prompt);
    assert_eq!(long.map(|p| p.chars().count()), Some(2000), "cut to what Claude reads");

    let blank = json!({ "type": "ai-title", "aiTitle": " ", "sessionId": "s" });
    assert_eq!(hint(&[untitled(), vec![blank]].concat()), first("Rename the sidebar component in the app"), "a blank title names nothing");
    for title in [
        json!({ "type": "ai-title", "aiTitle": "Sidebar rename", "sessionId": "s" }),
        json!({ "type": "custom-title", "customTitle": "mine" }),
    ] {
        assert_eq!(hint(&[untitled(), vec![title.clone()]].concat()), None, "{title}");
    }
}

#[test]
fn a_forks_file_hints_no_title_so_its_host_never_writes_its_parents_name_into_it() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let hint = |lines: &[Value]| title_hint(&session_file(dir.path(), "f", lines));
    // A fork ccm makes (`session::clone`) stamps `forkedFrom` on its deepest copied message, past the first prompt.
    let stamped = json!({ "forkedFrom": { "sessionId": "parent", "messageUuid": "m1" } });
    let made_here = [untitled(), vec![user("Then extract the tab bar", &stamped)]].concat();
    assert_eq!(hint(&made_here), None, "a fork made here");
    // A `--fork-session` fork names its parent in a `derived-from` line ahead of the copied messages.
    let derived = json!({ "type": "derived-from", "sessions": [{ "type": "claude_code_session", "id": "parent", "via": "fork" }] });
    assert_eq!(hint(&[vec![derived], untitled()].concat()), None, "a CLI fork");
    assert_eq!(title_asks(|spec| resume(spec, &made_here)), Vec::<String>::new(), "its host asks no persist: true title");
}

#[test]
fn a_resumed_untitled_session_asks_with_its_files_first_prompt() {
    assert_eq!(title_asks(|spec| resume(spec, &untitled())), ["Rename the sidebar component in the app"]);
}

#[test]
fn a_titled_session_is_never_asked_for_a_title() {
    // The hint, not the file, decides: the file holds no title.
    let asks = title_asks(|spec| {
        resume(spec, &[user("earlier", &json!({}))]);
        spec.title = None;
    });
    assert_eq!(asks, Vec::<String>::new());
}

#[test]
fn a_session_whose_cli_opts_out_of_nonessential_traffic_is_never_asked_for_a_title() {
    for key in ["CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "CLAUDE_CODE_DISABLE_TERMINAL_TITLE"] {
        assert_eq!(title_asks(|spec| spec.env.push((key.into(), "1".into()))), Vec::<String>::new(), "{key} keeps Claude's title call off");
    }
}

/// Claude's `command_lifecycle` for `id` at `state`; the asks it wrote back.
fn lifecycle(t: &mut Translator, id: &str, state: &str) -> Vec<Value> {
    let line = json!({ "type": "command_lifecycle", "command_uuid": id, "state": state, "uuid": "l1", "session_id": "s" });
    t.feed(&line.to_string(), 0).replies.iter().map(|l| parsed(l)).collect()
}

#[test]
fn a_new_session_asks_for_its_title_as_soon_as_claude_starts_its_first_typed_prompt() {
    let mut t = ready(NEW);
    prompt(&mut t, "p0", "/context");
    assert!(lifecycle(&mut t, "p0", "started").is_empty(), "a slash command may never reach the model");
    assert!(end(&mut t, &["p0"], 0, false).is_empty());
    prompt(&mut t, "p1", PROMPT);
    assert!(lifecycle(&mut t, "p1", "queued").is_empty(), "queued is not yet started");
    let asks = lifecycle(&mut t, "p1", "started");
    assert_eq!(asks.iter().map(|a| a["request"].clone()).collect::<Vec<_>>(), [ask(PROMPT)], "mid-turn, not at its end");
    assert!(end(&mut t, &["p1"], 3, false).is_empty(), "one ask at a time");
    answered(&mut t, &asks[0], json!({ "title": "Flaky login test" }));
    prompt(&mut t, "p2", "And now the signup test too, please");
    assert!(lifecycle(&mut t, "p2", "started").is_empty(), "a named session never asks again");
}

#[test]
fn a_started_prompt_too_short_to_name_is_not_asked_with_again_at_its_turns_end() {
    let mut t = ready(NEW);
    prompt(&mut t, "p1", "hi");
    let first = lifecycle(&mut t, "p1", "started");
    assert_eq!(first.iter().map(|a| a["request"].clone()).collect::<Vec<_>>(), [ask("hi")]);
    answered(&mut t, &first[0], json!({ "title": null }));
    assert!(end(&mut t, &["p1"], 1, false).is_empty(), "the same prompt is never asked with twice");
    prompt(&mut t, "p2", PROMPT);
    let second = lifecycle(&mut t, "p2", "started");
    assert_eq!(second.iter().map(|a| a["request"].clone()).collect::<Vec<_>>(), [ask(PROMPT)]);
}
