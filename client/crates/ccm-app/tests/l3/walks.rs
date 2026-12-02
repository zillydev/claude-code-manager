//! The first frame and a pointer walk through the real binary on the fake backend.

use ccm_core::fake::SESSION_IDS;

use crate::support::{Job, render, render_all};

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

#[test]
fn the_idle_scenario_snaps_its_rows_and_header() {
    let run = render(&Job { name: "idle-snap", scenario: "idle", script: None, tree_only: false });
    assert!(run.png.starts_with(PNG_MAGIC) && run.png.len() > PNG_MAGIC.len(), "--snap wrote a PNG");
    assert_eq!(run.tree.session_rows(), SESSION_IDS);
    assert_eq!(run.tree.text_in("header", "window-key"), Some("Window main#1"));
    assert_eq!(run.tree.text_in("header", "window-keys"), Some("Open: main#1"));
    // Headless runs never call on_ready, so no native window number reaches the state.
    assert_eq!(run.tree.text_in("header", "window-number"), Some("no native window"));
}

#[test]
fn a_click_walk_selects_a_row_opens_a_window_and_records_a_focus_request() {
    let [run] =
        <[_; 1]>::try_from(render_all(&[Job { name: "select-walk", scenario: "idle", script: Some("select-walk.json"), tree_only: true }]))
            .unwrap_or_else(|_| panic!("one job, one run"));
    let detail = run.tree.texts_under("detail-md");
    assert!(detail.iter().any(|t| t.contains("Add dark mode to settings")), "the tapped row is selected: {detail:?}");
    // A headless run opens no window, but the handle comes back and is listed under its nonce key; whether Rune
    // focuses it is a real-window check.
    assert_eq!(run.tree.text_in("window-2", "label"), Some("window#2 (focus requested)"));
}
