//! An open worker: its owner's row stands for it in the list, and a message or Keep in sidebar from its menu gives it a
//! row of its own until Return to workers.

use ccm_domain::SessionState;
use ccm_ui::state::open_url;
use ccm_ui::tokens::palette;

use super::family::{MIN, ROOT, family, small, worker};
use super::{count, listed, running};
use crate::chat::{enter, show};
use crate::support::{Replay, TALL, TestApp, click, elements, paints_in, rect, right_click, settle, stored_meta, type_text};

/// Shows worker `name` as a link to it does.
fn follow(app: &mut TestApp, name: &str) {
    let url = format!("claude-code-manager://session/{}", app.id(name));
    app.rt.update(|s, tx| open_url(s, &url, tx));
    app.until_shown(&app.sid(name));
    settle(&mut app.rt);
}

fn promoted(app: &TestApp, name: &str) -> bool {
    stored_meta(app).sessions.get(app.id(name)).is_some_and(|m| m.promoted)
}

#[test]
fn a_link_to_a_worker_reveals_and_marks_its_owners_row() {
    let mut app = family(small()).size((1280.0, 420.0)).start();
    let last = app.rt.state.session().visible().last().map(|r| r.id.clone()).unwrap();
    assert_ne!(last, app.sid(ROOT));
    follow(&mut app, "Rows");
    let row = app.row(ROOT);
    let ([_, y, _, h], [_, top, _, height]) = (rect(&app.rt, &row), rect(&app.rt, "session-rows"));
    assert!(y >= top - 0.5 && y + h <= top + height + 0.5, "the owner's row is in view");
    assert!(paints_in(&app.rt, &row, palette(true).selection), "and selected");
    let tree = elements(&app.rt);
    assert_eq!(tree.text_in(&row, "viewing"), Some("viewing Rows"));
    assert!(!tree.has("prompt-line") || tree.text_in(&row, "prompt").is_none(), "in place of its prompt");
    assert_eq!(tree.text_in("header-workers", "value"), Some("5"), "the button is the owner's");
}

#[test]
fn a_message_from_the_box_keeps_the_worker_in_the_sidebar() {
    let mut app = family(small()).size(TALL).replay("Rows", Replay::new("claude-wire/turn-reply")).start();
    show(&mut app, ROOT);
    follow(&mut app, "Rows");
    assert_eq!(app.rt.state.session().chat_placeholder(), "Message this worker (sending keeps it in sidebar)…");
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Use the shared token.");
    assert!(!listed(&app.rt, app.id("Rows")), "typing promises nothing");
    enter(&mut app.rt);
    settle(&mut app.rt);
    assert!(listed(&app.rt, app.id("Rows")));
    let (row, tree) = (app.row("Rows"), elements(&app.rt));
    assert_eq!(tree.text_in(&row, "from"), Some("from Build phase"));
    assert_eq!(tree.label_in(&row, "spawned-by"), Some("Spawned by Build phase"));
    assert!(!app.rt.state.session().chat_placeholder().contains("worker"));
    app.until_host("Rows", SessionState::Idle);
    assert!(app.wire("Rows").contains("Use the shared token."), "the message went out too");
    assert!(promoted(&app, "Rows"));
    assert_eq!(count(&app, ROOT).as_deref(), Some("4"));
}

#[test]
fn a_prompt_from_elsewhere_leaves_the_worker_with_its_owner() {
    let mut app = running(family(small()).size(TALL), "Rows", "end").start();
    super::prompt(&mut app, "Rows", SessionState::Running);
    assert!(!listed(&app.rt, app.id("Rows")) && !promoted(&app, "Rows"));
}

#[test]
fn keep_in_sidebar_takes_its_own_workers_along_and_return_to_workers_puts_it_back() {
    let mut app = family(small()).size(TALL).start();
    follow(&mut app, "Build phase");
    right_click(&mut app.rt, "session-header");
    assert!(!elements(&app.rt).has("action-return"));
    click(&mut app.rt, "action-keep");
    settle(&mut app.rt);
    let row = app.row("Build phase");
    assert_eq!((count(&app, "Build phase").as_deref(), count(&app, ROOT).as_deref()), (Some("2"), Some("2")));
    assert!(paints_in(&app.rt, &row, palette(true).selection), "the open row is its own now");
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "action-return");
    settle(&mut app.rt);
    assert!(!listed(&app.rt, app.id("Build phase")));
    assert_eq!(count(&app, ROOT).as_deref(), Some("5"));
    right_click(&mut app.rt, "session-header");
    click(&mut app.rt, "action-keep");
    settle(&mut app.rt);
    assert!(listed(&app.rt, app.id("Build phase")));
    app.pump_until("the choice stored", |rt| rt.state.session().data().meta_rev().is_some());
    assert!(ccm_core::timing::poll_until(crate::test_app::NEVER, || promoted(&app, "Build phase")));
}

#[test]
fn a_kept_worker_reads_as_unread_like_any_other_session() {
    let mut app = family(vec![worker("Rows", ROOT, 9 * MIN), worker("Header", ROOT, 8 * MIN)])
        .meta(|meta, ids| meta.sessions.get_mut(&ids["Rows"]).unwrap().promoted = true)
        .size(TALL)
        .start();
    app.advance_clock(MIN);
    app.land_turn("Header");
    app.land_turn("Rows");
    assert_eq!(super::status(&app, "Rows").as_deref(), Some("unread"));
    assert_eq!(super::status(&app, ROOT).as_deref(), Some("idle"));
}
