//! The queue tray by keys alone, as `QueueTray.tsx` binds them on a focused row: Enter edits (the text back in the box,
//! the box focused), Backspace withdraws (kept for ↑, focus to the next row or the box), Space opens the row, ↑ moves
//! to the older row and ⌃Enter sends the queue now.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_domain::backend::chat::{ChatCommand, PromptId};
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use super::{box_text, count, hosted, row, settled, show, withdrawn};
use crate::support::{SHIFT, focused, press, runtime_on, settle};

fn queued(rt: &Runtime<State>) -> Vec<(PromptId, String)> {
    rt.state.chat().map(|c| c.queued().map(|p| (p.prompt.clone(), p.text.clone())).collect()).unwrap_or_default()
}

fn key(rt: &mut Runtime<State>, k: Key) {
    press(rt, k, Mods::default());
}

#[test]
fn a_focused_rows_keys_edit_withdraw_open_and_send_the_queue_now() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    let rows = queued(&rt);
    let [(first, _), (second, second_text), (third, third_text)] = rows.as_slice() else { panic!("three queued: {rows:?}") };

    press(&mut rt, Key::Tab, SHIFT);
    assert_eq!(focused(&rt), Some(row(third)));
    key(&mut rt, Key::Up);
    assert_eq!(focused(&rt), Some(row(second)), "↑ moves to the older row");
    key(&mut rt, Key::Down);
    assert_eq!(focused(&rt), Some(row(third)), "↓ back to the newer one");

    key(&mut rt, Key::Enter);
    assert_eq!(withdrawn(&backend), std::slice::from_ref(third), "Enter edits the newest");
    assert_eq!(focused(&rt).as_deref(), Some("composer"), "and gives the box the caret");
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    assert_eq!(box_text(&rt), *third_text, "its text is back in the box");

    press(&mut rt, Key::Tab, SHIFT);
    assert_eq!(focused(&rt), Some(row(second)), "the newest row left is the middle one");
    key(&mut rt, Key::Backspace);
    assert_eq!(withdrawn(&backend), [third.clone(), second.clone()], "Backspace withdraws it");
    assert_eq!(focused(&rt).as_deref(), Some("composer"), "no newer row, so the box takes the caret");
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    assert_eq!(box_text(&rt), *third_text, "a withdrawn row stays out of the box");
    let kept = rt.state.chat().is_some_and(|c| c.timed.iter().any(|t| t.text == *second_text));
    assert!(kept && !box_text(&rt).contains(second_text.as_str()), "kept for ↑, out of the box");

    press(&mut rt, Key::Tab, SHIFT);
    assert_eq!(focused(&rt), Some(row(first)));
    key(&mut rt, Key::Text(" ".into()));
    assert!(rt.state.chat.queue_open.contains(first), "Space opens the row's whole text");
    press(&mut rt, Key::Enter, Mods { ctrl: true, ..Mods::default() });
    assert_eq!(count(&backend, |c| matches!(c, ChatCommand::SendNow { prompt: None })), 1, "⌃Enter on a row sends the queue now");
}

#[test]
fn after_a_withdraw_focus_stays_on_the_next_prompt_as_the_withdrawn_row_leaves() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    let rows = queued(&rt);
    let [(first, _), (second, _), (third, _)] = rows.as_slice() else { panic!("three queued: {rows:?}") };
    press(&mut rt, Key::Tab, SHIFT);
    key(&mut rt, Key::Up);
    key(&mut rt, Key::Up);
    assert_eq!(focused(&rt), Some(row(first)));
    key(&mut rt, Key::Backspace);
    assert_eq!(focused(&rt), Some(row(second)), "the next prompt's row");
    settled(&backend, &mut rt, &id);
    settle(&mut rt);
    assert!(!queued(&rt).iter().any(|(p, _)| p == first), "the withdrawn row left");
    assert_eq!(focused(&rt), Some(row(second)), "focus stayed on the same prompt as the rows below moved up");
    key(&mut rt, Key::Backspace);
    assert_eq!(withdrawn(&backend), [first.clone(), second.clone()], "the second Backspace takes the row it was meant for");
    let _ = third;
}
