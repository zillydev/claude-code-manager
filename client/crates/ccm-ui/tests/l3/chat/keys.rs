//! The pane's keys through the window's router: ⌃C stops a turn from the box and is the field's otherwise, ⌥P opens
//! the model menu, ⌘/ the keys sheet, and Esc closes the dock's menus and the sheet before it stops or blurs anything;
//! a letter typed or ⌘V pasted with nothing focused goes into the box, and ⌘V over a dialog or with no chat leaves it.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_domain::machines::focus::escape::{KeyFocus, OverlayKind};
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use super::{box_text, clipboard, hosted, show};
use super::{option_p, stops};
use crate::support::{click, cmd, escape, focused, press, runtime, runtime_on, settle, sid, type_text};
use crate::transcript::first_idle;

fn ctrl_c(rt: &mut Runtime<State>) {
    press(rt, Key::Text("c".into()), Mods { ctrl: true, ..Mods::default() });
}

#[test]
fn ctrl_c_in_the_box_stops_a_running_turn_and_keeps_the_text() {
    let Some(backend) = FakeBackend::scenario("claude-streaming").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    type_text(&mut rt, "next");
    assert!(rt.state.esc_snapshot().composer_has_text);
    ctrl_c(&mut rt);
    assert_eq!(stops(&backend), 1);
    assert_eq!(box_text(&rt), "next");
}

#[test]
fn ctrl_c_with_no_turn_running_stops_nothing() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(first_idle()));
    ctrl_c(&mut rt);
    assert_eq!(stops(&backend), 0);
}

#[test]
fn option_p_opens_the_model_menu_and_esc_closes_it_before_stopping_the_turn() {
    let Some(backend) = FakeBackend::scenario("claude-streaming").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    option_p(&mut rt);
    assert!(rt.state.chat.model.is_some(), "⌥P opens the menu");
    let top = rt.state.esc_snapshot().overlays.last().map(|o| o.kind);
    assert_eq!(top, Some(OverlayKind::Menu), "the menu is the top of the Esc stack");
    escape(&mut rt);
    assert!(rt.state.chat.model.is_none());
    assert_eq!(stops(&backend), 0, "the first Esc only closed the menu");
    escape(&mut rt);
    assert_eq!(stops(&backend), 1, "the next stops the reply");
}

#[test]
fn esc_closes_the_slash_menu_and_keeps_the_command_word() {
    let mut rt = runtime("idle");
    show(&mut rt, &sid(first_idle()));
    type_text(&mut rt, "/cl");
    assert!(rt.state.chat.slash.is_some(), "a leading command word opens the menu");
    escape(&mut rt);
    assert!(rt.state.chat.slash.is_none());
    assert_eq!(box_text(&rt), "/cl");
    assert_eq!(rt.state.focus(), KeyFocus::Composer, "Esc on the menu leaves focus in the box");
}

#[test]
fn cmd_slash_shows_the_keys_sheet_which_holds_the_pane_keys_until_esc_closes_it() {
    let mut rt = runtime("idle");
    show(&mut rt, &sid(first_idle()));
    cmd(&mut rt, '/');
    assert!(rt.state.chat.keys_open);
    option_p(&mut rt);
    assert!(rt.state.chat.model.is_none(), "the sheet is over the pane");
    escape(&mut rt);
    assert!(!rt.state.chat.keys_open);
    cmd(&mut rt, '/');
    cmd(&mut rt, '/');
    assert!(!rt.state.chat.keys_open, "⌘/ again closes it");
}

#[test]
fn a_letter_typed_with_nothing_focused_goes_into_the_box() {
    let mut rt = runtime("idle");
    crate::transcript::open(&mut rt, first_idle());
    assert_eq!(rt.state.focus(), KeyFocus::Body);
    type_text(&mut rt, "h");
    assert_eq!(box_text(&rt), "h");
}

#[test]
fn cmd_v_with_nothing_focused_pastes_into_the_box_and_gives_it_the_caret() {
    let (_, mut rt) = crate::transcript::long();
    let board = clipboard(&mut rt);
    click(&mut rt, "composer");
    type_text(&mut rt, "a ");
    click(&mut rt, "transcript-scroll");
    assert_ne!(focused(&rt).as_deref(), Some("composer"), "the click left the box");
    board.set_text("pasted\nline");
    cmd(&mut rt, 'v');
    settle(&mut rt);
    assert_eq!(box_text(&rt), "a pasted\nline", "at the caret the box kept");
    assert_eq!(focused(&rt).as_deref(), Some("composer"));

    let mut rt = runtime("idle");
    crate::transcript::open(&mut rt, first_idle());
    assert_eq!(rt.state.focus(), KeyFocus::Body);
    clipboard(&mut rt).set_text("hello");
    cmd(&mut rt, 'v');
    settle(&mut rt);
    assert_eq!(box_text(&rt), "hello");
    assert_eq!(focused(&rt).as_deref(), Some("composer"));
}

#[test]
fn cmd_v_over_a_dialog_from_a_sidebar_row_or_with_no_chat_leaves_the_box_alone() {
    let mut rt = runtime("idle");
    let board = clipboard(&mut rt);
    board.set_text("stray");
    cmd(&mut rt, 'v');
    settle(&mut rt);
    assert_eq!(rt.state.chat_provider(), None, "no session shown, so no chat");
    assert_eq!(box_text(&rt), "");
    assert_eq!(focused(&rt), None);

    crate::transcript::open(&mut rt, first_idle());
    cmd(&mut rt, ',');
    settle(&mut rt);
    cmd(&mut rt, 'v');
    settle(&mut rt);
    assert_eq!(box_text(&rt), "", "Settings is modal: the root never hears the paste");
    escape(&mut rt);
    settle(&mut rt);

    let row = format!("session:{}", first_idle());
    rt.update(move |_, tx| tx.focus(&row, true));
    settle(&mut rt);
    cmd(&mut rt, 'v');
    settle(&mut rt);
    assert_eq!(box_text(&rt), "", "a Tab-focused row keeps ⌘V out of the box, as it keeps a letter");
}
