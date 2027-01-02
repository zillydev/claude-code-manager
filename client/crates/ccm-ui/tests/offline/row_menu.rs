//! A session's actions menu through Rune's real input: a right-click on a row or the header, or the ⋯ a hover
//! reveals; its keys; where it lands near the window's edges; what closes it (Escape, a press, a wheel, the window
//! losing focus, each only the top layer); Copy link into the clipboard; and Delete's confirm per CLI.

use ccm_ui::WindowShell;
use ccm_ui::state::{Edit, MenuAnchor};
use rune::{Key, Mods, Runtime};

use crate::support::{CMD, NARROW, TALL, TestApp, click, click_with, elements, escape, inbox, press, rect, right_click, right_click_at};

fn app() -> TestApp {
    inbox().size(TALL).start()
}

/// `app` on a copy of its own, for the cases that delete.
fn deleting() -> TestApp {
    inbox().copied().size(TALL).start()
}

fn menu_open(rt: &Runtime<WindowShell>) -> bool {
    rt.state.session().row_menu().is_some() && elements(rt).has("row-menu")
}

/// Frames until fixture `names`' rows have left the list.
fn gone(app: &mut TestApp, names: &[&str]) {
    let ids: Vec<String> = names.iter().map(|n| app.id(n).to_owned()).collect();
    app.pump_until("the deleted rows to go", |rt| rt.state.session().rows().iter().all(|r| !ids.contains(&r.id.to_string())));
}

/// The files Claude's deletes moved into the Manager's trash, under the copy's Claude root.
fn trashed(app: &TestApp) -> Vec<String> {
    let dir = app.root.join("claude/.trash/claude-code-manager");
    let names = std::fs::read_dir(&dir).into_iter().flatten().filter_map(|e| e.ok()?.file_name().into_string().ok());
    names.filter(|n| n.ends_with(".jsonl")).collect()
}

#[test]
fn a_right_click_opens_the_rows_actions_at_the_pointer_without_opening_the_row() {
    let mut app = app();
    let row = app.row("inbox/discovery");
    let rt = &mut app.rt;
    let Some((x, y)) = rt.find(&row) else { panic!("no row") };
    right_click_at(rt, x, y);
    assert!(menu_open(rt));
    assert_eq!(rt.state.session().active_id(), None, "a right-click opens nothing");
    let tree = elements(rt);
    let labels: Vec<&str> =
        ["action-rename", "action-regenerate-title", "action-tags", "action-note", "action-copy-link", "action-archive", "action-delete"]
            .iter()
            .map(|k| tree.texts_under(k).first().copied().unwrap_or_else(|| panic!("no {k}")))
            .collect();
    assert_eq!(labels, ["Rename", "Regenerate title", "Tags…", "Note…", "Copy link", "Archive", "Delete…"]);
    let [mx, my, ..] = rect(rt, "row-menu");
    assert!((mx - x).abs() < 1.0 && my >= y && my - y < 12.0, "under the pointer: menu at ({mx}, {my}), press at ({x}, {y})");
}

#[test]
fn the_hover_more_button_opens_the_menu_under_itself_and_leaves_the_row_closed() {
    let mut app = app();
    let dark = app.sid("inbox/dark");
    let rt = &mut app.rt;
    let more = format!("more:{dark}");
    click(rt, &more);
    assert!(menu_open(rt));
    assert_eq!(rt.state.session().row_menu().map(|m| (m.session.clone(), m.anchor.clone())), Some((dark.clone(), MenuAnchor::More)));
    assert_eq!(rt.state.session().active_id(), None, "the ⋯ press is the button's, not the row's");
    let [_, by, _, bh] = rect(rt, &more);
    let [_, my, ..] = rect(rt, "row-menu");
    assert!(my >= by + bh, "the menu hangs under the ⋯");
}

#[test]
fn arrows_move_through_the_actions_and_return_takes_one() {
    let mut app = app();
    let row = app.row("inbox/discovery");
    let rt = &mut app.rt;
    right_click(rt, &row);
    for _ in 0..3 {
        press(rt, Key::Down, Mods::default());
    }
    press(rt, Key::Up, Mods::default());
    press(rt, Key::Down, Mods::default());
    press(rt, Key::Enter, Mods::default());
    assert!(!menu_open(rt), "taking an action closes the menu");
    assert_eq!(rt.state.session().editor().map(|e| e.edit), Some(Edit::Note), "Rename, Regenerate title, Tags…, then Note…");
}

#[test]
fn a_press_a_wheel_or_the_window_losing_focus_outside_closes_the_menu() {
    let mut app = app();
    let (row, other) = (app.row("inbox/discovery"), app.row("inbox/store"));
    let rt = &mut app.rt;
    right_click(rt, &row);
    click(rt, "main");
    assert!(!menu_open(rt), "a press outside");
    assert_eq!(rt.state.session().active_id(), None, "and the press goes no further");
    right_click(rt, &row);
    let Some((x, y)) = rt.find(&other) else { panic!("no row") };
    rt.wheel(x, y, -40.0);
    rt.frame(0.0);
    assert!(!menu_open(rt), "a wheel outside");
    right_click(rt, &row);
    rt.window_focus(false);
    rt.frame(0.0);
    assert!(!menu_open(rt), "the window losing focus");
}

#[test]
fn escape_closes_only_the_top_layer() {
    let mut app = app();
    let (picked, dark) = (app.row("inbox/discovery"), app.row("inbox/dark"));
    let rt = &mut app.rt;
    click_with(rt, &picked, CMD);
    right_click(rt, &dark);
    escape(rt);
    assert!(!menu_open(rt));
    assert_eq!(rt.state.session().selection().len(), 1, "the pick beneath the menu stays");
    right_click(rt, &dark);
    click(rt, "action-tags");
    assert_eq!(rt.state.session().editor().map(|e| e.edit), Some(Edit::Tags));
    escape(rt);
    assert!(rt.state.session().editor().is_none() && !elements(rt).has("tags-editor"));
    assert_eq!(rt.state.session().selection().len(), 1, "the editor went, the pick stays");
    escape(rt);
    assert!(rt.state.session().selection().is_empty());
}

#[test]
fn copy_link_puts_the_sessions_link_on_the_clipboard() {
    let mut app = app();
    let (row, id) = (app.row("agy-tool-cards"), app.id("agy-tool-cards").to_owned());
    let rt = &mut app.rt;
    let board = rune::clipboard::memory();
    rt.use_clipboard(&board);
    right_click(rt, &row);
    click(rt, "action-copy-link");
    rt.frame(0.0);
    let copied = board.text().map(|t| t.to_string());
    assert_eq!(copied, Some(format!("claude-code-manager://session/{id}")));
    assert!(!menu_open(rt));
}

#[test]
fn near_the_windows_bottom_and_right_edges_the_menu_flips_and_stays_inside() {
    let mut app = inbox().size(NARROW).start();
    let rt = &mut app.rt;
    let (w, h) = NARROW;
    let lowest = rt
        .elements()
        .into_iter()
        .filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("session:")) && e.rect[1] + e.rect[3] <= h)
        .max_by(|a, b| a.rect[1].total_cmp(&b.rect[1]))
        .unwrap_or_else(|| panic!("no row on screen"));
    let [rx, ry, rw, rh] = lowest.rect;
    let (x, y) = (rx + rw - 4.0, ry + rh - 4.0);
    right_click_at(rt, x, y);
    let [mx, my, mw, mh] = rect(rt, "row-menu");
    assert!(my + mh <= y + 1.0, "flipped above the pointer: menu {my}..{}, press at {y}", my + mh);
    assert!(mx >= 0.0 && my >= 0.0 && mx + mw <= w && my + mh <= h, "inside the window");
    escape(rt);

    let Some(lowest) = lowest.key else { panic!("an unkeyed row") };
    click(rt, &lowest);
    let [hx, hy, hw, hh] = rect(rt, "session-header");
    let (x, y) = (hx + hw - 2.0, hy + hh / 2.0);
    right_click_at(rt, x, y);
    let [mx, _, mw, _] = rect(rt, "row-menu");
    assert!(mx + mw <= w && mx < x, "clamped inside the right edge: menu {mx}..{}, window {w}", mx + mw);
}

#[test]
fn deleting_a_claude_session_asks_lightly_and_moves_just_it_to_the_trash() {
    let mut app = deleting();
    let row = app.row("inbox/discovery");
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "action-delete");
    let tree = elements(&app.rt);
    assert_eq!(tree.text("delete-title"), Some("Delete 1 session?"));
    assert_eq!(tree.text("delete-trash"), Some("Its file moves to ~/.claude/.trash/claude-code-manager/, not the macOS Trash."));
    assert!(!tree.has("delete-permanent"));
    assert_eq!(tree.texts_under("delete-confirm"), ["Delete"]);
    click(&mut app.rt, "delete-confirm");
    gone(&mut app, &["inbox/discovery"]);
    let id = app.id("inbox/discovery").to_owned();
    assert!(matches!(&trashed(&app)[..], [one] if one.starts_with(&id)), "{:?}", trashed(&app));
    assert_eq!(app.rt.state.session().rows().len() + 1, TestApp::read_only().rt.state.session().rows().len(), "only it went");
}

#[test]
fn deleting_an_agy_session_says_it_is_permanent() {
    let mut app = deleting();
    let row = app.row("agy-tool-cards");
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "action-delete");
    let tree = elements(&app.rt);
    let Some(says) = tree.text("delete-permanent") else { panic!("no permanent-delete wording") };
    assert!(says.contains("deleted permanently") && says.contains("cannot be restored"), "{says}");
    assert!(!tree.has("delete-trash"));
    assert_eq!(tree.texts_under("delete-confirm"), ["Delete permanently"]);
    click(&mut app.rt, "delete-confirm");
    gone(&mut app, &["agy-tool-cards"]);
    let db = app.root.join("agy-home/.gemini/antigravity-cli/conversations").join(format!("{}.db", app.id("agy-tool-cards")));
    assert!(!db.exists() && trashed(&app).is_empty(), "gone for good");
}

#[test]
fn on_a_row_in_a_pick_of_several_delete_takes_the_whole_pick() {
    let mut app = deleting();
    let (discovery, dark, store) = (app.row("inbox/discovery"), app.row("inbox/dark"), app.row("inbox/store"));
    click_with(&mut app.rt, &discovery, CMD);
    click_with(&mut app.rt, &dark, CMD);
    right_click(&mut app.rt, &dark);
    assert_eq!(elements(&app.rt).texts_under("action-delete"), ["Delete 2 sessions…"]);
    click(&mut app.rt, "action-delete");
    assert_eq!(elements(&app.rt).text("delete-title"), Some("Delete 2 sessions?"));
    click(&mut app.rt, "delete-confirm");
    gone(&mut app, &["inbox/discovery", "inbox/dark"]);
    assert_eq!(trashed(&app).len(), 2);
    right_click(&mut app.rt, &store);
    assert_eq!(elements(&app.rt).texts_under("action-delete"), ["Delete…"], "an unpicked row deletes only itself");
}
