//! A session's actions menu through Rune's real input: a right-click on a row or the header, or the ⋯ a hover
//! reveals; its keys; where it lands near the window's edges; what closes it (Escape, a press, a wheel, the window
//! losing focus, each only the top layer); Copy link into the clipboard; and Delete's confirm per CLI.

use std::sync::Arc;

use ccm_core::{Command, FakeBackend};
use ccm_domain::SessionId;
use ccm_ui::State;
use ccm_ui::state::{Edit, MenuAnchor};
use rune::{Key, Mods, Runtime};

use crate::session_rows::ns;
use crate::support::{
    CMD, NARROW, TALL, click, click_with, elements, escape, press, rect, right_click, right_click_at, runtime_with, sent, sid,
};

fn row(n: u32) -> String {
    format!("session:{}", ns(n))
}

fn inbox() -> (Arc<FakeBackend>, Runtime<State>) {
    let backend = Arc::new(FakeBackend::scenario("inbox").unwrap_or_else(|| panic!("inbox")));
    let rt = runtime_with(Arc::clone(&backend), TALL, true);
    (backend, rt)
}

fn menu_open(rt: &Runtime<State>) -> bool {
    rt.state.row_menu().is_some() && elements(rt).has("row-menu")
}

fn deletes(backend: &FakeBackend) -> Vec<Vec<SessionId>> {
    sent(backend, |c| match c {
        Command::Delete { sessions } => Some(sessions),
        _ => None,
    })
}

#[test]
fn a_right_click_opens_the_rows_actions_at_the_pointer_without_opening_the_row() {
    let (_, mut rt) = inbox();
    let Some((x, y)) = rt.find(&row(0x104)) else { panic!("no row") };
    right_click_at(&mut rt, x, y);
    assert!(menu_open(&rt));
    assert_eq!(rt.state.active_id(), None, "a right-click opens nothing");
    let tree = elements(&rt);
    let labels: Vec<&str> = ["action-rename", "action-tags", "action-note", "action-copy-link", "action-delete"]
        .iter()
        .map(|k| tree.texts_under(k).first().copied().unwrap_or_else(|| panic!("no {k}")))
        .collect();
    assert_eq!(labels, ["Rename", "Tags…", "Note…", "Copy link", "Delete…"]);
    let [mx, my, ..] = rect(&rt, "row-menu");
    assert!((mx - x).abs() < 1.0 && my >= y && my - y < 12.0, "under the pointer: menu at ({mx}, {my}), press at ({x}, {y})");
}

#[test]
fn the_hover_more_button_opens_the_menu_under_itself_and_leaves_the_row_closed() {
    let (_, mut rt) = inbox();
    let more = format!("more:{}", ns(0x106));
    click(&mut rt, &more);
    assert!(menu_open(&rt));
    assert_eq!(rt.state.row_menu().map(|m| (m.session.clone(), m.anchor.clone())), Some((sid(&ns(0x106)), MenuAnchor::More)));
    assert_eq!(rt.state.active_id(), None, "the ⋯ press is the button's, not the row's");
    let [_, by, _, bh] = rect(&rt, &more);
    let [_, my, ..] = rect(&rt, "row-menu");
    assert!(my >= by + bh, "the menu hangs under the ⋯");
}

#[test]
fn arrows_move_through_the_actions_and_return_takes_one() {
    let (_, mut rt) = inbox();
    right_click(&mut rt, &row(0x104));
    for _ in 0..2 {
        press(&mut rt, Key::Down, Mods::default());
    }
    press(&mut rt, Key::Up, Mods::default());
    press(&mut rt, Key::Down, Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    assert!(!menu_open(&rt), "taking an action closes the menu");
    assert_eq!(rt.state.editor().map(|e| e.edit), Some(Edit::Note), "Rename, Tags…, then Note…");
}

#[test]
fn a_press_a_wheel_or_the_window_losing_focus_outside_closes_the_menu() {
    let (_, mut rt) = inbox();
    right_click(&mut rt, &row(0x104));
    click(&mut rt, "main");
    assert!(!menu_open(&rt), "a press outside");
    assert_eq!(rt.state.active_id(), None, "and the press goes no further");
    right_click(&mut rt, &row(0x104));
    let Some((x, y)) = rt.find(&row(0x10a)) else { panic!("no row") };
    rt.wheel(x, y, -40.0);
    rt.frame(0.0);
    assert!(!menu_open(&rt), "a wheel outside");
    right_click(&mut rt, &row(0x104));
    rt.window_focus(false);
    rt.frame(0.0);
    assert!(!menu_open(&rt), "the window losing focus");
}

#[test]
fn escape_closes_only_the_top_layer() {
    let (_, mut rt) = inbox();
    click_with(&mut rt, &row(0x104), CMD);
    right_click(&mut rt, &row(0x106));
    escape(&mut rt);
    assert!(!menu_open(&rt));
    assert_eq!(rt.state.selection().len(), 1, "the pick beneath the menu stays");
    right_click(&mut rt, &row(0x106));
    click(&mut rt, "action-tags");
    assert_eq!(rt.state.editor().map(|e| e.edit), Some(Edit::Tags));
    escape(&mut rt);
    assert!(rt.state.editor().is_none() && !elements(&rt).has("tags-editor"));
    assert_eq!(rt.state.selection().len(), 1, "the editor went, the pick stays");
    escape(&mut rt);
    assert!(rt.state.selection().is_empty());
}

#[test]
fn copy_link_puts_the_sessions_link_on_the_clipboard() {
    let (_, mut rt) = inbox();
    let board = rune::clipboard::memory();
    rt.use_clipboard(&board);
    right_click(&mut rt, &row(0x108));
    click(&mut rt, "action-copy-link");
    rt.frame(0.0);
    let copied = board.text().map(|t| t.to_string());
    assert_eq!(copied, Some(format!("claude-code-manager://session/{}", ns(0x108))));
    assert!(!menu_open(&rt));
}

#[test]
fn near_the_windows_bottom_and_right_edges_the_menu_flips_and_stays_inside() {
    let backend = Arc::new(FakeBackend::scenario("inbox").unwrap_or_else(|| panic!("inbox")));
    let mut rt = runtime_with(backend, NARROW, true);
    let (w, h) = NARROW;
    let lowest = rt
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("session:")) && e.rect[1] + e.rect[3] <= h)
        .max_by(|a, b| a.rect[1].total_cmp(&b.rect[1]))
        .unwrap_or_else(|| panic!("no row on screen"));
    let [rx, ry, rw, rh] = lowest.rect;
    let (x, y) = (rx + rw - 4.0, ry + rh - 4.0);
    right_click_at(&mut rt, x, y);
    let [mx, my, mw, mh] = rect(&rt, "row-menu");
    assert!(my + mh <= y + 1.0, "flipped above the pointer: menu {my}..{}, press at {y}", my + mh);
    assert!(mx >= 0.0 && my >= 0.0 && mx + mw <= w && my + mh <= h, "inside the window");
    escape(&mut rt);

    let Some(lowest) = lowest.key else { panic!("an unkeyed row") };
    click(&mut rt, &lowest);
    let [hx, hy, hw, hh] = rect(&rt, "session-header");
    let (x, y) = (hx + hw - 2.0, hy + hh / 2.0);
    right_click_at(&mut rt, x, y);
    let [mx, _, mw, _] = rect(&rt, "row-menu");
    assert!(mx + mw <= w && mx < x, "clamped inside the right edge: menu {mx}..{}, window {w}", mx + mw);
}

#[test]
fn deleting_a_claude_session_asks_lightly_and_sends_just_it() {
    let (backend, mut rt) = inbox();
    right_click(&mut rt, &row(0x104));
    click(&mut rt, "action-delete");
    let tree = elements(&rt);
    assert_eq!(tree.text("delete-title"), Some("Delete 1 session?"));
    assert_eq!(tree.text("delete-trash"), Some("It moves to the Trash, where you can restore it."));
    assert!(!tree.has("delete-permanent"));
    assert_eq!(tree.texts_under("delete-confirm"), ["Delete"]);
    click(&mut rt, "delete-confirm");
    assert_eq!(deletes(&backend), [vec![sid(&ns(0x104))]]);
}

#[test]
fn deleting_an_agy_session_says_it_is_permanent() {
    let (backend, mut rt) = inbox();
    right_click(&mut rt, &row(0x108));
    click(&mut rt, "action-delete");
    let tree = elements(&rt);
    let Some(says) = tree.text("delete-permanent") else { panic!("no permanent-delete wording") };
    assert!(says.contains("deleted permanently") && says.contains("cannot be restored"), "{says}");
    assert!(!tree.has("delete-trash"));
    assert_eq!(tree.texts_under("delete-confirm"), ["Delete permanently"]);
    click(&mut rt, "delete-confirm");
    assert_eq!(deletes(&backend), [vec![sid(&ns(0x108))]]);
}

#[test]
fn on_a_row_in_a_pick_of_several_delete_takes_the_whole_pick() {
    let (backend, mut rt) = inbox();
    click_with(&mut rt, &row(0x104), CMD);
    click_with(&mut rt, &row(0x106), CMD);
    right_click(&mut rt, &row(0x106));
    assert_eq!(elements(&rt).texts_under("action-delete"), ["Delete 2 sessions…"]);
    click(&mut rt, "action-delete");
    assert_eq!(elements(&rt).text("delete-title"), Some("Delete 2 sessions?"));
    click(&mut rt, "delete-confirm");
    assert_eq!(deletes(&backend), [vec![sid(&ns(0x104)), sid(&ns(0x106))]]);
    right_click(&mut rt, &row(0x10a));
    assert_eq!(elements(&rt).texts_under("action-delete"), ["Delete…"], "an unpicked row deletes only itself");
}
