//! Dragging the handle between the panes resizes the sidebar within Settings' range, and within what the window leaves
//! the main pane: a narrow window shrinks the sidebar first, and below both minimums the sidebar holds its own.

use std::sync::Arc;

use ccm_core::{Command, FakeBackend};
use ccm_ui::State;
use ccm_ui::tokens::layout::{HANDLE_W, MAIN_MIN_W, SIDEBAR_MAX, SIDEBAR_MIN};
use rune::Runtime;

use crate::support::{NARROW, drag, runtime_with, width};

fn app(size: (f32, f32)) -> (Arc<FakeBackend>, Runtime<State>) {
    let backend = Arc::new(FakeBackend::new());
    let rt = runtime_with(Arc::clone(&backend), size, true);
    (backend, rt)
}

fn remembered(backend: &FakeBackend) -> Option<u32> {
    backend.sent().iter().rev().find_map(|c| if let Command::SaveSettings(c) = c { Some(c.ui.sidebar_width) } else { None })
}

#[test]
fn a_drag_resizes_the_sidebar_and_remembers_the_width() {
    let (backend, mut rt) = app(ccm_ui::tokens::WINDOW);
    assert_eq!(width(&rt, "sidebar"), 320.0, "Settings' default width");
    drag(&mut rt, "sidebar-handle", 100.0);
    assert_eq!(width(&rt, "sidebar"), 420.0);
    assert_eq!(rt.state.sidebar.requested(), 420);
    assert_eq!(remembered(&backend), Some(420));
    assert!(!rt.state.sidebar.dragging());
}

#[test]
fn a_drag_stops_at_both_ends_of_the_range() {
    let (_, mut rt) = app(ccm_ui::tokens::WINDOW);
    drag(&mut rt, "sidebar-handle", 900.0);
    assert_eq!(width(&rt, "sidebar"), f64::from(SIDEBAR_MAX));
    drag(&mut rt, "sidebar-handle", -900.0);
    assert_eq!(width(&rt, "sidebar"), f64::from(SIDEBAR_MIN));
}

#[test]
fn a_narrow_window_keeps_the_main_pane_at_its_minimum() {
    let (_, mut rt) = app(NARROW);
    assert_eq!(width(&rt, "sidebar"), 320.0, "820 wide fits the default");
    drag(&mut rt, "sidebar-handle", 300.0);
    let sidebar = width(&rt, "sidebar");
    assert_eq!(sidebar, f64::from(NARROW.0 - MAIN_MIN_W - HANDLE_W));
    assert_eq!(width(&rt, "main"), f64::from(MAIN_MIN_W));
}

#[test]
fn below_both_minimums_the_sidebar_holds_its_own_and_the_main_pane_gives_way() {
    let small = (560.0, 400.0);
    let (_, mut rt) = app(small);
    assert_eq!(width(&rt, "sidebar"), f64::from(SIDEBAR_MIN));
    assert_eq!(width(&rt, "main"), f64::from(small.0 - HANDLE_W) - f64::from(SIDEBAR_MIN));
    drag(&mut rt, "sidebar-handle", 200.0);
    assert_eq!(width(&rt, "sidebar"), f64::from(SIDEBAR_MIN));
}

#[test]
fn the_width_seeds_from_settings() {
    let mut data = crate::support::data("idle");
    data.settings.ui.sidebar_width = 480;
    let rt = runtime_with(Arc::new(FakeBackend::from_data(data)), ccm_ui::tokens::WINDOW, true);
    assert_eq!(width(&rt, "sidebar"), 480.0);
}

#[test]
fn a_drag_that_never_moves_the_edge_keeps_the_wider_width_settings_asked_for() {
    let mut data = crate::support::data("idle");
    data.settings.ui.sidebar_width = 500;
    let backend = Arc::new(FakeBackend::from_data(data));
    let mut rt = runtime_with(Arc::clone(&backend), NARROW, true);
    let room = NARROW.0 - MAIN_MIN_W - HANDLE_W;
    assert_eq!(width(&rt, "sidebar"), f64::from(room), "a narrow window draws less than asked");
    drag(&mut rt, "sidebar-handle", 0.2);
    assert_eq!((rt.state.sidebar.requested(), remembered(&backend)), (500, None), "nothing moved, nothing saved");
    rt.set_viewport(ccm_ui::tokens::WINDOW, 2.0);
    rt.frame(0.0);
    rt.frame(0.0);
    assert_eq!(width(&rt, "sidebar"), 500.0, "a wider window draws the width asked for again");
}
