//! Where keys go around the dock: ⌥P from the focused card hands the box the model menu, an open model menu closes
//! before another pane key acts, the `/` menu stays shut while a card waits, Esc in a field outside the chat and keys on
//! a Tab-focused control are theirs (Enter presses the dock's button, a letter stays out of the box), a card arriving
//! while the reader has nothing focused gives the box focus, the ⌘/ sheet holds every shortcut and closes on a switch,
//! `\` before a selection goes with it, and Retry leaves the caret in the box.

use std::sync::Arc;

use ccm_domain::backend::chat::ChatCommand;
use ccm_domain::machines::focus::escape::KeyFocus;
use ccm_ui::State;
use rune::{Key, Mods, Runtime};

use super::{answers, scenario};
use super::{box_text, count, enter, past_dwell, sends, show};
use super::{option_p, stops};
use crate::session_rows::ns;
use crate::support::{SHIFT, click, cmd, escape, focused, press, runtime_on, settle, sid, type_text};

/// Tab onto `key`, as keyboard traversal would leave it.
fn tab_to(rt: &mut Runtime<State>, key: &'static str) {
    rt.update(move |_, tx| tx.focus(key, true));
    settle(rt);
    assert_eq!(focused(rt).as_deref(), Some(key));
}

#[test]
fn option_p_from_the_focused_card_opens_the_menu_in_the_box_so_a_number_picks_a_model() {
    let backend = scenario("claude-question");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x501)));
    past_dwell(&backend, &mut rt);
    press(&mut rt, Key::Tab, SHIFT);
    assert!(rt.state.chat.card_focused, "Shift+Tab gave the card the keys");
    option_p(&mut rt);
    assert!(rt.state.chat.model.is_some());
    assert_eq!(rt.state.focus(), KeyFocus::Composer, "the box has the keys, as the chip gives them");
    press(&mut rt, Key::Text("2".into()), Mods::default());
    assert_eq!(answers(&backend), 0, "the number never reached the card");
    assert_eq!(count(&backend, |c| matches!(c, ChatCommand::SetModel { .. })), 1, "it picked the second model");
}

#[test]
fn a_pane_key_closes_the_open_model_menu_before_it_acts() {
    let backend = scenario("claude-question");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x501)));
    option_p(&mut rt);
    assert!(rt.state.chat.model.is_some());
    press(&mut rt, Key::Tab, SHIFT);
    assert!(rt.state.chat.model.is_none(), "Shift+Tab to the card closed the menu");
    assert!(rt.state.chat.card_focused);
    click(&mut rt, "composer");
    option_p(&mut rt);
    press(&mut rt, Key::PageUp, Mods::default());
    assert!(rt.state.chat.model.is_none(), "paging closed it too");
}

#[test]
fn a_slash_typed_while_a_card_waits_is_the_cards_write_in_not_a_command() {
    let backend = scenario("claude-question");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x501)));
    past_dwell(&backend, &mut rt);
    type_text(&mut rt, "/co");
    assert!(rt.state.chat.slash.is_none(), "no menu over a waiting card");
    enter(&mut rt);
    assert!(sends(&backend).is_empty(), "nothing went out as a prompt: {:?}", sends(&backend));
}

#[test]
fn esc_in_the_sidebar_filter_leaves_the_turn_a_card_waits_in_alone() {
    let backend = scenario("permission-warning");
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(&ns(0x801)));
    click(&mut rt, "session-filter");
    assert_eq!(rt.state.focus(), KeyFocus::Other);
    escape(&mut rt);
    assert_eq!(stops(&backend), 0);
}

#[test]
fn keys_on_a_tab_focused_button_are_the_buttons_and_never_the_boxs() {
    let backend = scenario("permission-warning");
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = sid(&ns(0x801));
    show(&mut rt, &id);
    past_dwell(&backend, &mut rt);
    let row: &'static str = Box::leak(format!("session:{id}").into_boxed_str());
    tab_to(&mut rt, row);
    type_text(&mut rt, "h");
    assert_eq!(box_text(&rt), "", "a letter on a sidebar row stays out of the box");
    escape(&mut rt);
    assert_eq!(stops(&backend), 0, "Esc on a sidebar row never stops the turn");
    click(&mut rt, "composer");
    type_text(&mut rt, "not that");
    tab_to(&mut rt, "chat-action");
    enter(&mut rt);
    assert_eq!(answers(&backend), 1, "Enter on the dock's button presses it (Deny with the box's text)");
}

#[test]
fn a_card_arriving_while_nothing_has_focus_gives_the_box_its_keys() {
    let backend = scenario("claude-question");
    let mut rt = runtime_on(Arc::clone(&backend));
    crate::transcript::open(&mut rt, &ns(0x501));
    assert_eq!(rt.state.focus(), KeyFocus::Composer, "the box takes the card's Enter and arrows at once");
}

#[test]
fn the_keys_sheet_holds_the_windows_shortcuts_and_closes_on_a_switch() {
    let mut rt = crate::support::runtime("idle");
    let first = sid(crate::transcript::first_idle());
    show(&mut rt, &first);
    cmd(&mut rt, '/');
    assert!(rt.state.chat.keys_open);
    cmd(&mut rt, ',');
    assert!(!rt.state.settings_open(), "⌘, waits until the sheet closes");
    escape(&mut rt);
    assert!(!rt.state.chat.keys_open);
    cmd(&mut rt, '/');
    let Some(other) = rt.state.rows().iter().map(|r| r.id.clone()).find(|r| *r != first) else { panic!("another session") };
    // A switch by link or shortcut, not a click outside the sheet (which closes it anyway).
    rt.update(move |s, _| s.select(&other));
    settle(&mut rt);
    assert!(!rt.state.chat.keys_open, "the sheet went with the session it was shown over");
}

#[test]
fn backslash_then_enter_over_a_selection_drops_the_backslash_too() {
    let mut rt = crate::support::runtime("idle");
    show(&mut rt, &sid(crate::transcript::first_idle()));
    type_text(&mut rt, "run this\\word");
    rt.update(|s, _| s.chat.draft.set_selection(9, 13));
    enter(&mut rt);
    assert_eq!(box_text(&rt), "run this\n");
}

#[test]
fn retry_leaves_the_caret_in_the_box() {
    let backend = scenario("error-states");
    let mut rt = runtime_on(Arc::clone(&backend));
    crate::transcript::open(&mut rt, &ns(0x906));
    rt.update(|_, tx| tx.blur());
    settle(&mut rt);
    click(&mut rt, "notice-retry");
    assert_eq!(sends(&backend), ["continue"]);
    assert_eq!(focused(&rt).as_deref(), Some("composer"));
}
