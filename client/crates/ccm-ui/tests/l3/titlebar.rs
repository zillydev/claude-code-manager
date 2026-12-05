//! Every window's frame: a standard titled macOS window, whose traffic lights sit in AppKit's own titlebar above the
//! content, so the sidebar's tab strip starts at the content's top-left corner with nothing drawn over it.

use ccm_ui::State;
use rune::{ChromeInsets, Runtime};

use crate::support::{rect, runtime, second_window};

/// Headless runs report the window's chrome as its real window would at rest: with content under a full-size
/// titlebar, `leading` is the traffic lights' trailing edge (`Cx::titlebar_inset`).
fn assert_tab_strip_uncovered(rt: &Runtime<State>, window: &str) {
    assert_eq!(rt.chrome_insets(), ChromeInsets::default(), "{window}: the window draws nothing over its content");
    let [x, y, ..] = rect(rt, "tab-strip");
    assert_eq!((x, y), (0.0, 0.0), "{window}: the tab strip opens the sidebar at the content's corner");
}

#[test]
fn the_first_window_keeps_the_tab_strip_clear_of_the_traffic_lights() {
    assert_tab_strip_uncovered(&runtime("idle"), "main");
}

#[test]
fn a_new_window_shares_the_standard_titlebar() {
    let first = runtime("idle");
    let (key, second) = second_window(&first, None);
    assert_tab_strip_uncovered(&second, &key.to_string());
}
