//! An Agy turn that waits on its background work says so: over agy 1.5.22's recorded handshake and first prompt, a
//! turn starts a command and a subagent agy keeps running (written to its conversation's database as agy writes
//! them), then streams nothing, after its last tool call completed and again after a `usage_update` left its text block
//! open; the activity row reads `Waiting on 2 tasks` both times, from the wire through the real host to `row_line`.

use ccm_core::testkit::{AgyBackground, agy_background};
use ccm_domain::Provider;
use ccm_ui::State;
use rune::{Key, Mods, Runtime};
use serde_json::{Value, json};

use super::text_of;
use crate::support::{Replay, Seed, TestApp, click, new_session, press, type_text};

const SESSION: &str = "3ee1c1fb-3d5e-4153-97a1-812e39f37596";

fn update(update: Value) -> String {
    let msg = json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": SESSION, "update": update } });
    json!({ "dir": "in", "proc": "a", "msg": msg }).to_string()
}

fn chunk(text: &str) -> String {
    update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } }))
}

/// `acp-session`'s handshake and first prompt (lines 1–14), a background wait, then that prompt's reply (line 19).
fn waiting_trace(dir: &std::path::Path) -> String {
    let recorded = std::fs::read_to_string(format!("{}/agy-wire/acp-session.jsonl", crate::test_app::fixtures::FIXTURES))
        .unwrap_or_else(|e| panic!("{e}"));
    let lines: Vec<&str> = recorded.lines().collect();
    let call = json!({ "CommandLine": "cargo test --workspace" });
    let started = json!({ "sessionUpdate": "tool_call", "toolCallId": "call_bg", "name": "run_command", "title": "cargo test --workspace",
        "status": "in_progress", "kind": "execute", "rawInput": call });
    let done = json!({ "sessionUpdate": "tool_call_update", "toolCallId": "call_bg", "status": "completed" });
    let usage = json!({ "sessionUpdate": "usage_update", "used": 9_322, "size": 1_048_576, "mark": "after-usage" });
    let mut kept: Vec<String> = lines[..14].iter().map(|l| (*l).to_owned()).collect();
    kept.extend([chunk("Starting the tests."), update(started), update(done), chunk("Waiting for them."), update(usage)]);
    kept.push(lines[18].to_owned());
    let path = dir.join("acp-waiting.jsonl");
    std::fs::write(&path, kept.join("\n") + "\n").unwrap_or_else(|e| panic!("{e}"));
    path.display().to_string()
}

fn phrase(rt: &Runtime<State>) -> Option<String> {
    text_of(rt, "activity-phrase")
}

/// Frames until the row waits, with `streamed` (text the newest chunk said) folded first, so a row still waiting from
/// before it never passes.
fn waiting(app: &mut TestApp, what: &str, streamed: &str) {
    let folded = |rt: &Runtime<State>| rt.state.chat().is_some_and(|c| c.live.blocks().iter().any(|b| b.text.contains(streamed)));
    app.pump_until(what, |rt| folded(rt) && phrase(rt).as_deref() == Some("Waiting on 2 tasks"));
}

#[test]
fn an_agy_turn_waiting_on_its_background_work_says_what_it_waits_on() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let play = Replay::new(&waiting_trace(dir.path()))
        .hold("chunk", "Starting the tests.")
        .hold("tool", "Waiting for them.")
        .hold("usage", "\"stopReason\"");
    let mut app = Seed::new().settings(|c| c.ui.default_new_provider = Provider::Agy).replay_agy(play).start();
    new_session(&mut app.rt);
    app.pump_until("the new session's pane", |rt| rt.state.active_id().is_some());
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Run the workspace tests and research the codebase.");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.hold("chunk");
    let store = ccm_core::real::agy_store(&app.config.path().join("agy-home"));
    let items = [
        AgyBackground::Task { tool: "run_command", command: "cargo test --workspace", title: "Workspace unit tests", daemon: false },
        AgyBackground::Subagent { type_name: "self", role: "Codebase Researcher" },
        AgyBackground::Task { tool: "schedule", command: "*/5 * * * *", title: "Every 5m · check CI", daemon: true },
    ];
    agy_background(&store, SESSION, &app.root, &items, app.now_ms() - 60_000).unwrap_or_else(|e| panic!("{e}"));
    app.release("chunk");
    app.hold("tool");
    waiting(&mut app, "the row waiting once the last tool call completed", "Starting the tests.");
    app.release("tool");
    app.hold("usage");
    waiting(&mut app, "the row waiting once the call ended with its text block open", "Waiting for them.");
    app.release("usage");
}
