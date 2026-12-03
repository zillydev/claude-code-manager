//! The first frames: the sidebar lists every session by its name with its status, tags and note, the main pane shows
//! the empty state until a row is pressed, then the session's header.

use ccm_core::fake::SESSION_IDS;

use std::sync::Arc;

use ccm_core::FakeBackend;

use crate::support::{click, elements, fresh_replies, runtime, runtime_on};

fn row(id: &str) -> String {
    format!("session:{id}")
}

#[test]
fn the_idle_scenario_lists_every_session_in_order_by_its_name() {
    let rt = runtime("idle");
    let tree = elements(&rt);
    assert_eq!(tree.session_rows(), SESSION_IDS);
    assert_eq!(tree.text_in(&row(SESSION_IDS[0]), "title"), Some("Fix the flaky login test"));
    // An alias names the row, and the latest prompt shows beneath it.
    assert_eq!(tree.text_in(&row(SESSION_IDS[2]), "title"), Some("Discovery cache profile"));
    assert_eq!(tree.text_in(&row(SESSION_IDS[2]), "prompt"), Some("Profile discovery."));
    assert_eq!(tree.text_in(&row(SESSION_IDS[0]), "project"), Some("web-app"));
    assert_eq!(tree.label_in(&row(SESSION_IDS[0]), "provider"), Some("claude"));
    assert!(tree.has("tag:bug") && tree.has("tag:perf"), "the rows carry their tags");
    assert_eq!(tree.label_in(&row(SESSION_IDS[1]), "note"), Some("Has a note"));
    assert_eq!(tree.label_in(&row(SESSION_IDS[0]), "status"), Some("idle"), "what was there at launch reads as read");
}

#[test]
fn the_busy_scenario_marks_its_running_session() {
    let rt = runtime("busy");
    let tree = elements(&rt);
    let states: Vec<Option<&str>> = SESSION_IDS.iter().map(|id| tree.label_in(&row(id), "status")).collect();
    assert_eq!(states, [Some("running"), Some("idle"), Some("idle")]);
}

#[test]
fn the_inbox_scenario_draws_every_status_and_both_providers() {
    let backend = Arc::new(FakeBackend::scenario("inbox").unwrap_or_else(|| panic!("inbox")));
    let mut rt = runtime_on(Arc::clone(&backend));
    fresh_replies(&mut rt, &backend);
    let tree = elements(&rt);
    let rows = tree.session_rows();
    assert_eq!(rows.len(), 12);
    let labels: Vec<&str> = rows.iter().filter_map(|id| tree.label_in(&row(id), "status")).collect();
    for status in ["running", "waiting for you", "unread", "idle"] {
        assert!(labels.contains(&status), "{status} in {labels:?}");
    }
    let providers: Vec<&str> = rows.iter().filter_map(|id| tree.label_in(&row(id), "provider")).collect();
    assert!(providers.contains(&"claude") && providers.contains(&"agy"), "{providers:?}");
}

#[test]
fn the_empty_state_shows_until_a_row_is_pressed_then_its_header_names_the_session() {
    let mut rt = runtime("idle");
    let tree = elements(&rt);
    assert_eq!(tree.text("empty-title"), Some("No session open"));
    assert!(!tree.has("session-header"));
    click(&mut rt, &row(SESSION_IDS[2]));
    assert_eq!(rt.state.active_id().map(ToString::to_string).as_deref(), Some(SESSION_IDS[2]));
    let tree = elements(&rt);
    assert!(!tree.has("empty-state"));
    assert_eq!(
        tree.texts_under("session-header"),
        ["core", "Discovery cache profile", "› Profile discovery.", "Default", "Details"],
        "one line: project, name, latest prompt, then the buttons"
    );
    assert_eq!(tree.label_in("session-header", "provider"), Some("claude"));
    assert!(tree.has("transcript") && tree.has("reading-column"));
}

#[test]
fn an_empty_scenario_says_there_are_no_sessions() {
    let rt = runtime("empty");
    let tree = elements(&rt);
    assert!(tree.session_rows().is_empty());
    assert_eq!(tree.text("empty-title"), Some("No sessions yet"));
}
