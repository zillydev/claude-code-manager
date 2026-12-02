//! The first frame on the idle scenario: the header names the window, the rows list every session.

use ccm_core::fake::SESSION_IDS;

use crate::support::{click, elements, runtime};

#[test]
fn the_idle_scenario_lists_every_session_in_order() {
    let rt = runtime("idle");
    let tree = elements(&rt);
    assert_eq!(tree.session_rows(), SESSION_IDS);
    let first = format!("session:{}", SESSION_IDS[0]);
    assert_eq!(tree.text_in(&first, "title"), Some("Fix the flaky login test"));
    assert_eq!(tree.text_in(&first, "state"), Some("idle"));
}

#[test]
fn the_header_shows_the_main_windows_nonce_key_and_no_native_window() {
    let rt = runtime("idle");
    assert_eq!(rt.state.key().to_string(), "main#1");
    let tree = elements(&rt);
    assert_eq!(tree.text("window-key"), Some("Window main#1"));
    assert_eq!(tree.text("window-keys"), Some("Open: main#1"));
    // headless_runtime never runs on_ready, so no native handle reaches the state.
    assert_eq!(rt.state.window_number(), None);
    assert_eq!(tree.text("window-number"), Some("no native window"));
}

#[test]
fn pressing_a_row_selects_it() {
    let mut rt = runtime("idle");
    click(&mut rt, &format!("session:{}", SESSION_IDS[1]));
    assert_eq!(rt.state.selected().map(|r| r.id.to_string()).as_deref(), Some(SESSION_IDS[1]));
}

#[test]
fn the_busy_scenario_marks_its_running_session() {
    let rt = runtime("busy");
    let tree = elements(&rt);
    let states: Vec<Option<&str>> = SESSION_IDS.iter().map(|id| tree.text_in(&format!("session:{id}"), "state")).collect();
    assert_eq!(states, [Some("running"), Some("idle"), Some("idle")]);
}
