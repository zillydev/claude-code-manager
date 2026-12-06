//! Dragging the handle between the panes resizes the sidebar within Settings' range, and within what the window leaves
//! the main pane: a narrow window shrinks the sidebar first, and below both minimums the sidebar holds its own.

use ccm_ui::tokens::layout::{HANDLE_W, MAIN_MIN_W, SIDEBAR_MAX, SIDEBAR_MIN};

use crate::support::{NARROW, Seed, TestApp, drag, stored_settings, width};

fn app(size: (f32, f32)) -> TestApp {
    Seed::new().empty().size(size).start()
}

/// The sidebar width `config.json` holds once the backend has saved it.
fn remembered(app: &mut TestApp, want: u32) -> u32 {
    let config = app.config.clone();
    let saved = move |_: &_| ccm_core::persist::ConfigStore::new(config.config_json()).load().ui.sidebar_width == want;
    app.pump_until("the saved width", saved);
    stored_settings(app).ui.sidebar_width
}

#[test]
fn a_drag_resizes_the_sidebar_and_remembers_the_width() {
    let mut app = app(ccm_ui::tokens::WINDOW);
    let rt = &mut app.rt;
    assert_eq!(width(rt, "sidebar"), 320.0, "Settings' default width");
    drag(rt, "sidebar-handle", 100.0);
    assert_eq!(width(rt, "sidebar"), 420.0);
    assert_eq!(rt.state.sidebar.requested(), 420);
    assert!(!rt.state.sidebar.dragging());
    assert_eq!(remembered(&mut app, 420), 420);
}

#[test]
fn a_drag_stops_at_both_ends_of_the_range() {
    let mut app = app(ccm_ui::tokens::WINDOW);
    let rt = &mut app.rt;
    drag(rt, "sidebar-handle", 900.0);
    assert_eq!(width(rt, "sidebar"), f64::from(SIDEBAR_MAX));
    drag(rt, "sidebar-handle", -900.0);
    assert_eq!(width(rt, "sidebar"), f64::from(SIDEBAR_MIN));
}

#[test]
fn a_narrow_window_keeps_the_main_pane_at_its_minimum() {
    let mut app = app(NARROW);
    let rt = &mut app.rt;
    assert_eq!(width(rt, "sidebar"), 320.0, "820 wide fits the default");
    drag(rt, "sidebar-handle", 300.0);
    let sidebar = width(rt, "sidebar");
    assert_eq!(sidebar, f64::from(NARROW.0 - MAIN_MIN_W - HANDLE_W));
    assert_eq!(width(rt, "main"), f64::from(MAIN_MIN_W));
}

#[test]
fn below_both_minimums_the_sidebar_holds_its_own_and_the_main_pane_gives_way() {
    let small = (560.0, 400.0);
    let mut app = app(small);
    let rt = &mut app.rt;
    assert_eq!(width(rt, "sidebar"), f64::from(SIDEBAR_MIN));
    assert_eq!(width(rt, "main"), f64::from(small.0 - HANDLE_W) - f64::from(SIDEBAR_MIN));
    drag(rt, "sidebar-handle", 200.0);
    assert_eq!(width(rt, "sidebar"), f64::from(SIDEBAR_MIN));
}

#[test]
fn the_width_seeds_from_settings() {
    let app = Seed::new().settings(|c| c.ui.sidebar_width = 480).start();
    assert_eq!(width(&app.rt, "sidebar"), 480.0);
}

#[test]
fn a_drag_that_never_moves_the_edge_keeps_the_wider_width_settings_asked_for() {
    let mut app = Seed::new().settings(|c| c.ui.sidebar_width = 500).size(NARROW).start();
    let rt = &mut app.rt;
    let room = NARROW.0 - MAIN_MIN_W - HANDLE_W;
    assert_eq!(width(rt, "sidebar"), f64::from(room), "a narrow window draws less than asked");
    drag(rt, "sidebar-handle", 0.2);
    assert_eq!((rt.state.sidebar.requested(), stored_settings(&app).ui.sidebar_width), (500, 500), "nothing moved, nothing saved");
    let rt = &mut app.rt;
    rt.set_viewport(ccm_ui::tokens::WINDOW, 2.0);
    rt.frame(0.0);
    rt.frame(0.0);
    assert_eq!(width(rt, "sidebar"), 500.0, "a wider window draws the width asked for again");
}
