//! Agy's command and subagent keep the first RPC open. Only a second prompt on stdin releases it.

use ccm_core::testkit::{AgyBackground, agy_background};
use ccm_domain::Provider;
use ccm_domain::machines::focus::escape::TurnActivity;
use ccm_ui::WindowShell;
use rune::{Key, Mods, Runtime};
use serde_json::{Value, json};

use super::{box_text, enter, queue, text_of};
use crate::support::{CMD, Replay, SHIFT, Seed, TestApp, click, elements, escape, new_session, press, type_text};

const SESSION: &str = "3ee1c1fb-3d5e-4153-97a1-812e39f37596";

fn update(update: Value) -> String {
    let msg = json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": SESSION, "update": update } });
    json!({ "dir": "in", "proc": "a", "msg": msg }).to_string()
}

fn chunk(text: &str) -> String {
    update(json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } }))
}

// The second prompt must reach stdin before the replay releases the first RPC.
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
    kept.extend([lines[19].to_owned(), lines[18].to_owned(), chunk("Follow-up received."), lines[29].to_owned()]);
    let path = dir.join("acp-waiting.jsonl");
    std::fs::write(&path, kept.join("\n") + "\n").unwrap_or_else(|e| panic!("{e}"));
    path.display().to_string()
}

fn phrase(rt: &Runtime<WindowShell>) -> Option<String> {
    text_of(rt, "activity-phrase")
}

/// Frames until the row waits, with `streamed` (text the newest chunk said) folded first, so a row still waiting from
/// before it never passes.
fn waiting(app: &mut TestApp, what: &str, streamed: &str) {
    let folded =
        |rt: &Runtime<WindowShell>| rt.state.session().chat().is_some_and(|c| c.live.blocks().iter().any(|b| b.text.contains(streamed)));
    app.pump_until(what, |rt| folded(rt) && phrase(rt).as_deref() == Some("Waiting on 2 tasks"));
}

fn send_during_wait(mods: Option<Mods>) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let play = Replay::new(&waiting_trace(dir.path()))
        .hold("chunk", "Starting the tests.")
        .hold("tool", "Waiting for them.")
        .hold("end", "Follow-up received.");
    let mut app = Seed::new().settings(|c| c.ui.default_new_provider = Provider::Agy).replay_agy(play).start();
    new_session(&mut app.rt);
    app.pump_until("the new session's pane", |rt| rt.state.session().active_id().is_some());
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Run the workspace tests and research the codebase.");
    enter(&mut app.rt);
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

    waiting(&mut app, "the row waiting once the call ended with its text block open", "Waiting for them.");
    assert_eq!(app.rt.state.session().turn(), TurnActivity::Idle);
    assert_eq!(elements(&app.rt).label("chat-action"), Some("Send (Enter)"));
    escape(&mut app.rt);
    click(&mut app.rt, "composer");
    press(&mut app.rt, Key::Command('.'), CMD);
    press(&mut app.rt, Key::Text("c".into()), Mods { ctrl: true, ..Mods::default() });
    type_text(&mut app.rt, "Report");
    press(&mut app.rt, Key::Enter, SHIFT);
    type_text(&mut app.rt, "progress");
    assert_eq!(box_text(&app.rt), "Report\nprogress");
    let tree = elements(&app.rt);
    assert_eq!(tree.label("chat-action"), Some("Send (Enter)"));
    assert!(!tree.has("chat-interrupt") && !tree.has("chat-queue"));
    match mods {
        Some(m) => press(&mut app.rt, Key::Enter, m),
        None => click(&mut app.rt, "chat-action"),
    }
    app.hold("end");
    let input = std::fs::read_to_string(app.config.path().join("cli/stdin-agy.log")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(input.matches("session/prompt").count(), 2, "{input}");
    assert!(input.contains("Report\\nprogress") && !input.contains("session/cancel"), "{input}");
    app.pump_until("the follow-up owns the turn", |rt| rt.state.session().turn() == TurnActivity::Running);
    assert_eq!(elements(&app.rt).label("chat-action"), Some("Stop (Esc)"));
    assert!(elements(&app.rt).has("tasks-chip"));
    type_text(&mut app.rt, "more");
    let tree = elements(&app.rt);
    assert_eq!(tree.label("chat-action"), Some("Steer the running reply (Enter)"));
    assert!(tree.has("chat-queue") && tree.has("chat-interrupt"));
    app.release("end");
    app.pump_until("the turn over", |rt| rt.state.session().chat().is_some_and(|c| !c.busy()));
    assert_eq!(elements(&app.rt).label("chat-action"), Some("Send (Enter)"));
}

#[test]
fn a_click_and_the_send_keys_reach_agy_before_the_waiting_rpc_ends() {
    for mods in [None, Some(Mods::default()), Some(CMD), Some(Mods { ctrl: true, ..Mods::default() })] {
        send_during_wait(mods);
    }
}

#[test]
fn a_queued_prompt_goes_out_once_only_background_tasks_remain() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let play = Replay::new(&waiting_trace(dir.path()))
        .hold("chunk", "Starting the tests.")
        .hold("tool", "Waiting for them.")
        .hold("end", "Follow-up received.");
    let mut app = Seed::new().settings(|c| c.ui.default_new_provider = Provider::Agy).replay_agy(play).start();
    new_session(&mut app.rt);
    app.pump_until("the new session's pane", |rt| rt.state.session().active_id().is_some());
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Run the workspace tests and research the codebase.");
    enter(&mut app.rt);
    app.hold("chunk");
    app.pump_until("the foreground turn", |rt| rt.state.session().turn() == TurnActivity::Running);
    type_text(&mut app.rt, "Summarize failures");
    queue(&mut app.rt);
    app.pump_until("the prompt queued while foreground work runs", |rt| elements(rt).has("queued-send-now"));
    let store = ccm_core::real::agy_store(&app.config.path().join("agy-home"));
    let items = [
        AgyBackground::Task { tool: "run_command", command: "cargo test --workspace", title: "Workspace unit tests", daemon: false },
        AgyBackground::Subagent { type_name: "self", role: "Codebase Researcher" },
    ];
    app.release("chunk");
    app.hold("tool");
    let before = std::fs::read_to_string(app.config.path().join("cli/stdin-agy.log")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(before.matches("session/prompt").count(), 1, "queued prompt waits while foreground work runs: {before}");
    app.release("tool");
    app.pump_until("foreground reply streamed", |rt| {
        rt.state.session().chat().is_some_and(|c| c.live.blocks().iter().any(|b| b.text.contains("Waiting for them.")))
    });
    // The parent goes idle with background tasks still running once its foreground turn finishes.
    agy_background(&store, SESSION, &app.root, &items, app.now_ms() - 60_000).unwrap_or_else(|e| panic!("{e}"));
    app.hold("end");
    let input = std::fs::read_to_string(app.config.path().join("cli/stdin-agy.log")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(input.matches("session/prompt").count(), 2, "{input}");
    assert!(input.contains("Summarize failures") && !input.contains("session/cancel"), "{input}");
    app.pump_until("the drained prompt owns the turn", |rt| {
        let queued = rt.state.session().chat_queued();
        rt.state.session().turn() == TurnActivity::Running && queued.len() == 1 && queued[0].steering
    });
    assert!(!elements(&app.rt).has("queued-send-now"), "a drained prompt is steering, not queued");
    app.release("end");
    app.pump_until("the turn over", |rt| rt.state.session().chat().is_some_and(|c| !c.busy()));
    assert_eq!(elements(&app.rt).label("chat-action"), Some("Send (Enter)"));
}
