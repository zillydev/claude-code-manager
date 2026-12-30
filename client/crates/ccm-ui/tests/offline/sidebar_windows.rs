//! The sidebar's collapse and width belong to each window: ⌘B and a drag in one window leave Settings and every other
//! window as they were, and Settings' sidebar defaults reach only windows opened after they are saved.

use ccm_domain::backend::settings::Config;
use ccm_ui::WindowShell;
use rune::Runtime;

use crate::support::{Seed, TestApp, click, cmd, drag, elements, escape, frames, stored_settings, width};

/// A window's live sidebar: collapsed, and the width it asks for.
fn sidebar(rt: &Runtime<WindowShell>) -> (bool, u32) {
    (rt.state.session().sidebar.collapsed, rt.state.session().sidebar.requested())
}

/// Settings as this window holds them and as `config.json` holds them are both still `want`.
fn unsaved(app: &mut TestApp, want: &Config, what: &str) {
    app.settle();
    assert_eq!(app.rt.state.session().config(), want, "{what}: the window's settings");
    assert_eq!(&stored_settings(app), want, "{what}: config.json");
}

#[test]
fn cmd_b_and_a_drag_change_only_their_own_window() {
    let mut app = Seed::new().empty().start();
    let (_, mut second) = app.second_window(None);
    let stored = app.rt.state.session().config().clone();
    assert_eq!(sidebar(&second), (false, 320), "both windows start from Settings' defaults");

    drag(&mut app.rt, "sidebar-handle", 100.0);
    assert_eq!(width(&app.rt, "sidebar"), 420.0);
    cmd(&mut app.rt, 'b');
    assert!(!elements(&app.rt).has("sidebar"));
    frames(&mut [&mut app.rt, &mut second]);
    unsaved(&mut app, &stored, "a drag and ⌘B");
    frames(&mut [&mut app.rt, &mut second]);
    assert_eq!(sidebar(&app.rt), (true, 420));
    assert_eq!(sidebar(&second), (false, 320), "the other window keeps its own sidebar");
    assert_eq!(width(&second, "sidebar"), 320.0);

    cmd(&mut second, 'b');
    frames(&mut [&mut app.rt, &mut second]);
    unsaved(&mut app, &stored, "⌘B in the second window");
    assert_eq!(sidebar(&app.rt), (true, 420), "and the first keeps its own");
}

#[test]
fn settings_defaults_reach_only_windows_opened_after_them() {
    let mut app = Seed::new().empty().start();
    let (_, mut open) = app.second_window(None);
    drag(&mut open, "sidebar-handle", 60.0);
    let live = sidebar(&open);
    assert_eq!(live, (false, 380));

    cmd(&mut app.rt, ',');
    click(&mut app.rt, "setting-sidebar-collapsed");
    for _ in 0..4 {
        click(&mut app.rt, "sidebar-width-up");
    }
    escape(&mut app.rt);
    frames(&mut [&mut app.rt, &mut open]);
    let defaults = &app.rt.state.session().config().ui;
    assert_eq!((defaults.sidebar_collapsed, defaults.sidebar_width), (true, 400));
    assert_eq!(open.state.session().config().ui.sidebar_width, 400, "the open window heard the save");
    assert_eq!(sidebar(&app.rt), (false, 320), "the window that saved them keeps its own sidebar");
    assert_eq!(sidebar(&open), live, "an open window keeps its own sidebar");

    let (_, newer) = app.second_window(None);
    assert_eq!(sidebar(&newer), (true, 400), "a window opened after the save starts from the new defaults");
    assert!(elements(&newer).has("sidebar-rail") && !elements(&newer).has("sidebar"));
}
