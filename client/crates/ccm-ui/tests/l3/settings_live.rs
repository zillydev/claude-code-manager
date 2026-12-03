//! A saved setting restyles every open window at once: the theme, font size, density and reading column redraw the
//! whole window, while the default appearance mode reaches only windows opened after it.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_core::fake::SESSION_IDS;
use ccm_ui::State;
use ccm_ui::tokens::palette;
use rune::Runtime;

use crate::support::{click, cmd, escape, frames, menu_item, paints, rect, runtime_on, second_window, settle};

fn title_h(rt: &Runtime<State>) -> f32 {
    let all = rt.elements();
    let found = all.into_iter().find(|e| e.key.as_deref() == Some("title") && !e.exiting);
    found.map_or_else(|| panic!("no row title"), |e| e.rect[3])
}

fn row_h(rt: &Runtime<State>) -> f32 {
    rect(rt, &format!("session:{}", SESSION_IDS[0]))[3]
}

#[test]
fn the_window_restyles_as_each_setting_saves() {
    let mut rt = runtime_on(Arc::new(FakeBackend::new()));
    click(&mut rt, &format!("session:{}", SESSION_IDS[0]));
    let (title, row, column) = (title_h(&rt), row_h(&rt), rect(&rt, "reading-column")[2]);
    assert_eq!(column, 14.0 * 56.0, "Centred: 56 ems of the 14 pt body");

    cmd(&mut rt, ',');
    click(&mut rt, "font-size-up");
    click(&mut rt, "font-size-up");
    assert!(title_h(&rt) > title, "the rows' text grew behind the dialog");
    click(&mut rt, "font-size-down");
    click(&mut rt, "font-size-down");
    click(&mut rt, "density-compact");
    assert!(row_h(&rt) < row, "compact rows: {} < {row}", row_h(&rt));
    click(&mut rt, "reading-wide");
    assert!(rect(&rt, "reading-column")[2] > column, "Wide takes the whole pane");
    click(&mut rt, "theme-light");
    escape(&mut rt);
    settle(&mut rt);
    assert!(paints(&rt, palette(false).bg) && !paints(&rt, palette(true).bg), "GitHub Light everywhere");
}

#[test]
fn every_open_window_applies_a_save() {
    let mut first = runtime_on(Arc::new(FakeBackend::new()));
    let (_, mut second) = second_window(&first, None);
    let before = title_h(&second);
    cmd(&mut first, ',');
    click(&mut first, "font-size-up");
    click(&mut first, "theme-light");
    frames(&mut [&mut first, &mut second]);
    assert_eq!(second.state.config().typography.font_size, 15);
    assert!(title_h(&second) > before, "the other window's rows grew too");
    settle(&mut second);
    assert!(paints(&second, palette(false).bg) && !paints(&second, palette(true).bg), "and it went light");

    cmd(&mut second, ',');
    click(&mut second, "theme-github-dark");
    frames(&mut [&mut first, &mut second]);
    assert_eq!(first.state.config().theme, "github-dark", "a save from the second window reaches the first");
}

#[test]
fn the_default_mode_reaches_only_windows_opened_after_it() {
    let mut rt = runtime_on(Arc::new(FakeBackend::new()));
    cmd(&mut rt, ',');
    click(&mut rt, "settings-default-mode");
    let item = menu_item(&rt, "Conversation");
    click(&mut rt, &item);
    assert_eq!(rt.state.config().appearance.default_mode, "conversation");
    assert_eq!(rt.state.mode().id, "default", "an open window keeps its own mode");
    let (_, other) = second_window(&rt, None);
    assert_eq!(other.state.mode().id, "conversation", "a new window starts in it");
}
