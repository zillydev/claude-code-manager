//! A saved setting restyles every open window at once: the theme, font size, density and reading column redraw the
//! whole window, and the default appearance mode moves the sessions in every window that have no mode of their own.

use ccm_ui::WindowShell;
use ccm_ui::tokens::palette;
use rune::Runtime;

use crate::support::{Seed, TestApp, click, cmd, escape, frames, menu_item, paints, reading_column, rect, settle};

fn app() -> TestApp {
    Seed::new().start()
}

fn title_h(rt: &Runtime<WindowShell>) -> f32 {
    let all = rt.elements();
    let found = all.into_iter().find(|e| e.key.as_deref() == Some("title") && !e.exiting);
    found.map_or_else(|| panic!("no row title"), |e| e.rect[3])
}

fn row_h(rt: &Runtime<WindowShell>) -> f32 {
    let first = rt.state.session().visible().next().map(|r| format!("session:{}", r.id)).unwrap_or_else(|| panic!("no row"));
    rect(rt, &first)[3]
}

#[test]
fn the_window_restyles_as_each_setting_saves() {
    let mut app = app();
    let login = app.row("inbox/login");
    let rt = &mut app.rt;
    click(rt, &login);
    let (title, row, column) = (title_h(rt), row_h(rt), reading_column(rt)[2]);
    assert_eq!(column, 14.0 * 56.0, "Centred: 56 ems of the 14 pt body");

    cmd(rt, ',');
    click(rt, "font-size-up");
    click(rt, "font-size-up");
    assert!(title_h(rt) > title, "the rows' text grew behind the dialog");
    click(rt, "font-size-down");
    click(rt, "font-size-down");
    click(rt, "density-compact");
    assert!(row_h(rt) < row, "compact rows: {} < {row}", row_h(rt));
    click(rt, "reading-wide");
    assert!(reading_column(rt)[2] > column, "Wide takes the whole pane");
    click(rt, "theme-light");
    escape(rt);
    settle(rt);
    assert!(paints(rt, palette(false).bg) && !paints(rt, palette(true).bg), "GitHub Light everywhere");
}

#[test]
fn every_open_window_applies_a_save() {
    let mut app = app();
    let (_, mut second) = app.second_window(None);
    let first = &mut app.rt;
    let before = title_h(&second);
    cmd(first, ',');
    click(first, "font-size-up");
    click(first, "theme-light");
    frames(&mut [&mut *first, &mut second]);
    assert_eq!(second.state.session().config().typography.font_size, 15);
    assert!(title_h(&second) > before, "the other window's rows grew too");
    settle(&mut second);
    assert!(paints(&second, palette(false).bg) && !paints(&second, palette(true).bg), "and it went light");

    cmd(&mut second, ',');
    click(&mut second, "theme-github-dark");
    frames(&mut [&mut *first, &mut second]);
    assert_eq!(first.state.session().config().theme, "github-dark", "a save from the second window reaches the first");
}

#[test]
fn the_default_mode_reaches_every_window_showing_a_session_without_its_own() {
    let mut app = app();
    let (_, mut other) = app.second_window(None);
    let rt = &mut app.rt;
    cmd(rt, ',');
    click(rt, "settings-default-mode");
    let item = menu_item(rt, "Conversation");
    click(rt, &item);
    frames(&mut [&mut *rt, &mut other]);
    assert_eq!(rt.state.session().config().appearance.default_mode, "conversation");
    assert_eq!(rt.state.session().mode().id, "conversation", "this window follows at once");
    assert_eq!(other.state.session().mode().id, "conversation", "and so does an open one");
    let (_, newer) = app.second_window(None);
    assert_eq!(newer.state.session().mode().id, "conversation", "a new window starts in it");
}
