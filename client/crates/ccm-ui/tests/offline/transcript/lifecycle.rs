//! I1: one open per window. Showing a session opens a fresh view and closes the last; nothing shown, a deleted session
//! and the window's close close it; an event for any other view, or another window's, never lands here.

use std::sync::Arc;

use ccm_domain::backend::transcript::TranscriptDelta;
use ccm_ui::state::WindowEvent;
use ccm_ui::state::on_close;

use super::{drawn_rows, open};
use crate::support::{Seed, TestApp, click, elements, frames, right_click, settle};

#[test]
fn showing_a_session_opens_a_fresh_view_and_closes_the_last() {
    let mut app = TestApp::read_only();
    open(&mut app, "inbox/login");
    let Some(first) = app.rt.state.session().transcript_view().view() else { panic!("a view") };
    assert_eq!(app.rt.state.session().transcript().map(|t| t.session.clone()), Some(app.sid("inbox/login")));
    assert!(!drawn_rows(&app.rt).is_empty(), "its turns draw");
    open(&mut app, "inbox/dark");
    let Some(second) = app.rt.state.session().transcript_view().view() else { panic!("a view") };
    assert!(second > first, "a fresh view number");
    assert_eq!(app.rt.state.session().transcript().map(|t| t.session.clone()), Some(app.sid("inbox/dark")));
    let row = app.row("inbox/dark");
    click(&mut app.rt, &row);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().transcript_view().view(), Some(second), "showing the same session again opens nothing");
    app.rt.update(on_close);
    assert_eq!(app.rt.state.session().transcript_view().view(), None, "the window's close closes its view");
}

#[test]
fn an_answer_for_a_closed_view_drops_and_the_live_one_lands() {
    let mut app = TestApp::read_only();
    open(&mut app, "inbox/login");
    let old = app.rt.state.session().transcript_view().view().unwrap_or_else(|| panic!("a view"));
    let Some(stale) = app.rt.state.session().transcript().cloned() else { panic!("a transcript") };
    let stray = stale.turns.first().cloned().unwrap_or_else(|| panic!("a turn"));
    open(&mut app, "inbox/dark");
    let live = app.rt.state.session().transcript_view().view().unwrap_or_else(|| panic!("a view"));
    let key = app.rt.state.key().clone();
    let shared = Arc::clone(app.rt.state.shared());
    shared.deliver(&key, WindowEvent::Transcript { view: old, transcript: Box::new(stale) });
    let delta = TranscriptDelta { from: 0, turns: vec![stray.clone()], ..TranscriptDelta::default() };
    shared.deliver(&key, WindowEvent::TranscriptDelta { view: old, delta });
    app.rt.frame(0.0);
    assert_eq!(app.rt.state.session().transcript().map(|t| t.session.clone()), Some(app.sid("inbox/dark")));
    assert_eq!(app.rt.state.session().transcript_view().view(), Some(live));
    assert!(app.rt.state.session().transcript().is_some_and(|t| t.turns.iter().all(|t| t.uuid != stray.uuid)));
}

#[test]
fn each_window_hears_only_its_own_view() {
    let mut app = TestApp::read_only();
    let (_, mut other) = app.second_window(None);
    open(&mut app, "inbox/login");
    let dark = app.sid("inbox/dark");
    click(&mut other, &format!("session:{dark}"));
    app.pump_with(&mut [&mut other], "the other window's transcript", |_, o| {
        o[0].state.session().transcript().is_some_and(|t| t.session == dark)
    });
    frames(&mut [&mut app.rt, &mut other]);
    assert_eq!(app.rt.state.session().transcript().map(|t| t.session.clone()), Some(app.sid("inbox/login")));
    assert_eq!(other.state.session().transcript().map(|t| t.session.clone()), Some(dark));
    assert_ne!(app.rt.state.session().transcript_view().view(), other.state.session().transcript_view().view());
}

#[test]
fn a_deleted_session_closes_its_view() {
    let mut app = Seed::new().copied().size(crate::support::TALL).start();
    open(&mut app, "inbox/login");
    let row = app.row("inbox/login");
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "action-delete");
    click(&mut app.rt, "delete-confirm");
    app.pump_until("the view to close", |rt| {
        rt.state.session().transcript().is_none() && rt.state.session().transcript_view().view().is_none()
    });
    assert_eq!(app.rt.state.session().active_id(), None);
    assert!(!elements(&app.rt).has("transcript"));
}
