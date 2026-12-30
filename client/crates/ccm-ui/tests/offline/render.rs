//! The first frames: the sidebar lists every session by its name with its status, tags and note, the main pane shows
//! the empty state until a row is pressed, then the session's header.

use ccm_ui::state::display_name;

use crate::support::{Seed, busy, click, elements, every_status, inbox};

#[test]
fn the_list_shows_every_session_in_order_by_its_name() {
    let app = inbox().start();
    let tree = elements(&app.rt);
    let order: Vec<String> = app.rt.state.session().visible().map(|r| r.id.to_string()).collect();
    let drawn = tree.session_rows();
    assert_eq!(drawn[..], order[..drawn.len()], "newest first, as many as the window shows");
    let login = app.listed("inbox/login");
    assert_eq!(tree.text_in(&app.row("inbox/login"), "title"), Some(login.title.as_str()));
    // An alias names the row, and the latest prompt shows beneath it.
    assert_eq!(tree.text_in(&app.row("inbox/tokens"), "title"), Some("Tokens"));
    assert_eq!(tree.text_in(&app.row("inbox/tokens"), "prompt"), Some(app.listed("inbox/tokens").title.as_str()));
    assert_eq!(tree.text_in(&app.row("inbox/login"), "project"), Some("web-app"));
    assert_eq!(tree.label_in(&app.row("inbox/login"), "provider"), Some("claude"));
    assert!(tree.has("tag:bug") && tree.has("tag:feature"), "the rows carry their tags");
    assert_eq!(tree.label_in(&app.row("inbox/discovery"), "note"), Some("Has a note"));
    assert_eq!(tree.label_in(&app.row("inbox/login"), "status"), Some("idle"), "what was there at launch reads as read");
}

#[test]
fn a_running_session_is_marked() {
    let app = busy(Seed::new(), "inbox/login");
    let tree = elements(&app.rt);
    let states: Vec<Option<&str>> =
        ["inbox/login", "inbox/dark", "inbox/tokens"].iter().map(|n| tree.label_in(&app.row(n), "status")).collect();
    assert_eq!(states, [Some("running"), Some("idle"), Some("idle")]);
}

#[test]
fn the_list_draws_every_status_and_both_providers() {
    let app = every_status(inbox().size(crate::support::TALL));
    let tree = elements(&app.rt);
    let rows = tree.session_rows();
    let labels: Vec<&str> = rows.iter().filter_map(|id| tree.label_in(&format!("session:{id}"), "status")).collect();
    for status in ["running", "waiting for you", "unread", "idle"] {
        assert!(labels.contains(&status), "{status} in {labels:?}");
    }
    let providers: Vec<&str> = rows.iter().filter_map(|id| tree.label_in(&format!("session:{id}"), "provider")).collect();
    assert!(providers.contains(&"claude") && providers.contains(&"agy"), "{providers:?}");
}

#[test]
fn the_empty_state_shows_until_a_row_is_pressed_then_its_header_names_the_session() {
    let mut app = inbox().start();
    let tree = elements(&app.rt);
    assert_eq!(tree.text("empty-title"), Some("No session open"));
    assert!(!tree.has("session-header"));
    let row = app.row("inbox/tokens");
    click(&mut app.rt, &row);
    assert_eq!(app.rt.state.session().active_id(), Some(&app.sid("inbox/tokens")));
    let listed = app.listed("inbox/tokens");
    let (name, prompt) = display_name(&listed, app.rt.state.session().data().meta.sessions.get(listed.id.as_str()));
    let tree = elements(&app.rt);
    assert!(!tree.has("empty-state"));
    let prompt = format!("› {}", prompt.unwrap_or_default());
    assert_eq!(
        tree.texts_under("session-header"),
        ["web-app", name.as_str(), prompt.as_str(), "Todos", "Default", "Details"],
        "one line: project, name, latest prompt, then the buttons"
    );
    assert_eq!(tree.label_in("session-header", "provider"), Some("claude"));
    assert!(tree.has("transcript") && tree.has("reading-column"));
}

#[test]
fn an_empty_store_says_there_are_no_sessions() {
    let app = Seed::new().empty().start();
    let tree = elements(&app.rt);
    assert!(tree.session_rows().is_empty());
    assert_eq!(tree.text("empty-title"), Some("No sessions yet"));
}
