//! The queue tray's keys: with three prompts queued behind a running turn, Backspace on the first row withdraws it and
//! moves focus to the next prompt's row, and focus stays on that prompt as the withdrawn row leaves and the rows below
//! move up, so a second Backspace withdraws the row it was meant for. The recorded `queue-withdraw` trace queues three
//! prompts behind a long reply and answers a `cancel_async_message` for each of the first two with their `cancelled`
//! lifecycle lines. Follow-ups sent before the CLI says its turn runs wait in the tray from the start.

use ccm_domain::SessionState::Running;
use ccm_domain::backend::chat::PromptId;
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use super::{HOSTED, enter, on_its_way, sent};
use crate::support::{Replay, SHIFT, Seed, focused, press, settle, type_text};

fn queued(rt: &Runtime<State>) -> Vec<(PromptId, String)> {
    rt.state.chat().map(|c| c.queued().map(|p| (p.prompt.clone(), p.text.clone())).collect()).unwrap_or_default()
}

fn row(prompt: &PromptId) -> String {
    ccm_ui::state::chat::queue_row(prompt)
}

fn key(rt: &mut Runtime<State>, k: Key) {
    press(rt, k, Mods::default());
}

#[test]
fn after_a_withdraw_focus_stays_on_the_next_prompt_as_the_withdrawn_row_leaves() {
    let mut app = sent(Seed::new(), Replay::new("claude-wire/queue-withdraw"), "Count to three hundred.", Running);
    for text in ["Then the docs.", "Then the tests.", "Then the release notes."] {
        type_text(&mut app.rt, text);
        enter(&mut app.rt);
    }
    // A row Claude has not yet said it queued is not its to give back: Backspace waits for all three.
    app.pump_until("three queued", |rt| queued(rt).len() == 3 && rt.state.chat_queued().iter().all(|q| !q.sending));
    let rows = queued(&app.rt);
    let [(first, _), (second, _), _] = rows.as_slice() else { panic!("three queued: {rows:?}") };
    press(&mut app.rt, Key::Tab, SHIFT);
    key(&mut app.rt, Key::Up);
    key(&mut app.rt, Key::Up);
    assert_eq!(focused(&app.rt), Some(row(first)));
    key(&mut app.rt, Key::Backspace);
    assert_eq!(focused(&app.rt), Some(row(second)), "the next prompt's row");
    app.pump_until("the withdrawn row left", |rt| !queued(rt).iter().any(|(p, _)| p == first));
    settle(&mut app.rt);
    assert_eq!(focused(&app.rt), Some(row(second)), "focus stayed on the same prompt as the rows below moved up");
    key(&mut app.rt, Key::Backspace);
    app.pump_until("the second withdrawn", |rt| !queued(rt).iter().any(|(p, _)| p == second));
    app.barrier(HOSTED);
    let wire = app.wire(HOSTED);
    let expected = [first.0.as_str(), second.0.as_str()];
    assert_eq!(cancelled(&wire), expected, "the second Backspace took the row it was meant for: {wire}");
}

/// The `message_uuid` of every `cancel_async_message` request on `wire`, in the order they were sent.
fn cancelled(wire: &str) -> Vec<String> {
    wire.lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|msg| msg["request"]["subtype"] == "cancel_async_message")
        .map(|msg| msg["request"]["message_uuid"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn jsonl(path: &std::path::Path) -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(path).unwrap();
    text.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

/// Backspace and Enter on a row still `Sending…` do nothing: Claude has not queued it, so it is not Claude's to give
/// back, and the row stays as it was rather than waiting dimmed for an answer that never comes. Once Claude queues it,
/// Backspace withdraws it.
#[test]
fn keys_on_a_row_still_sending_leave_it_be() {
    let play = Replay::new("claude-wire/queue-withdraw").hold("queued", &first_follow_up_queued());
    let mut app = sent(Seed::new(), play, "Count to three hundred.", Running);
    for text in ["Then the docs.", "Then the tests.", "Then the release notes."] {
        type_text(&mut app.rt, text);
        enter(&mut app.rt);
    }
    app.hold("queued");
    app.pump_until("three sending", |rt| rt.state.chat_queued().len() == 3);
    assert!(app.rt.state.chat_queued().iter().all(|q| q.sending), "Claude has queued none of them");
    let first = queued(&app.rt)[0].0.clone();
    press(&mut app.rt, Key::Tab, SHIFT);
    key(&mut app.rt, Key::Up);
    key(&mut app.rt, Key::Up);
    assert_eq!(focused(&app.rt), Some(row(&first)));
    key(&mut app.rt, Key::Backspace);
    key(&mut app.rt, Key::Enter);
    settle(&mut app.rt);
    assert_eq!(focused(&app.rt), Some(row(&first)), "focus stays on the row the keys did nothing to");
    assert!(app.rt.state.chat_queued().iter().all(|q| !q.taking), "no row waits dimmed: {:?}", app.rt.state.chat_queued());
    app.release("queued");
    app.pump_until("three queued", |rt| rt.state.chat_queued().iter().all(|q| !q.sending));
    key(&mut app.rt, Key::Backspace);
    app.pump_until("the first withdrawn", |rt| !queued(rt).iter().any(|(p, _)| *p == first));
    assert_eq!(super::on_wire(&mut app, HOSTED, "cancel_async_message"), 1, "{}", app.wire(HOSTED));
}

/// The uuid of Claude's earliest `queued` line for `queue-withdraw`'s first follow-up, the `user` input after the
/// opening prompt, matched on its `command_uuid` so the initial turn's own `queued` line never stands in for it.
fn first_follow_up_queued() -> String {
    let path = std::path::Path::new(crate::test_app::fixtures::FIXTURES).join("claude-wire/queue-withdraw.jsonl");
    let side = |rows: &[serde_json::Value], key: &str| -> Vec<serde_json::Value> {
        rows.iter().filter_map(|row| serde_json::from_str(row[key].as_str()?).ok()).collect()
    };
    let rows = jsonl(&path);
    let inputs = side(&rows, "stdin");
    let mut prompts = inputs.iter().filter(|msg| msg["type"] == "user").filter_map(|msg| msg["uuid"].as_str());
    let follow_up = prompts.nth(1).expect("record queue-withdraw with a follow-up behind its opening prompt");
    side(&rows, "stdout")
        .iter()
        .find(|e| e["type"] == "command_lifecycle" && e["state"] == "queued" && e["command_uuid"] == follow_up)
        .and_then(|e| e["uuid"].as_str().map(str::to_owned))
        .expect("record queue-withdraw with Claude queueing its first follow-up")
}

/// Sent after the CLI has the first prompt and before it says the turn runs (the row reads Running, the box's run is
/// idle), each follow-up waits in the tray as it is sent, and stays there as Claude queues it.
#[test]
fn follow_ups_sent_before_the_cli_says_it_runs_wait_in_the_tray() {
    let mut app = on_its_way("claude-wire/queue-withdraw", "Count to three hundred.");
    for text in ["Then the docs.", "Then the tests.", "Then the release notes."] {
        type_text(&mut app.rt, text);
        enter(&mut app.rt);
    }
    // The CLI is held, so this is the box's own verdict, before Claude says anything of them.
    app.pump_until("three in the tray as they are sent", |rt| queued(rt).len() == 3);
    app.release("running");
    app.pump_until("three queued by Claude", |rt| queued(rt).len() == 3 && rt.state.chat_queued().iter().all(|q| !q.sending));
    let withdrawable = app.rt.state.chat().map_or(0, |c| c.withdrawable().len());
    assert_eq!(withdrawable, 3, "Claude's queue and the tray agree");
}

/// Edit in one window and Withdraw in a second one that has not redrawn since: the first ask wins app-wide, so the
/// prompt comes back into the box that asked for it, not to recall, and Claude is asked once.
#[test]
fn a_second_windows_withdraw_never_redirects_an_edit_in_flight() {
    let mut app = sent(Seed::new(), Replay::new("claude-wire/queue-withdraw"), "Count to three hundred.", Running);
    for text in ["Then the docs.", "Then the tests.", "Then the release notes."] {
        type_text(&mut app.rt, text);
        enter(&mut app.rt);
    }
    app.pump_until("three queued", |rt| queued(rt).len() == 3 && rt.state.chat_queued().iter().all(|q| !q.sending));
    let (first, text) = queued(&app.rt)[0].clone();
    let (_, mut other) = app.second_window(Some(app.sid(HOSTED)));
    app.rt.state.queue_edit(first.clone());
    other.state.queue_withdraw(first.clone());
    app.pump_with(&mut [&mut other], "the prompt back in the box that asked", |rt, _| rt.state.chat.draft.text.contains(&text));
    let recalled = app.rt.state.chat().map_or(0, |c| c.timed.len());
    assert_eq!(recalled, 0, "nothing went to recall");
    assert_eq!(super::on_wire(&mut app, HOSTED, "cancel_async_message"), 1, "{}", app.wire(HOSTED));
}
