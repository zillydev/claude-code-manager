//! The dock through the pointer and keys a user has: the one button acting as the role it showed, the queue tray's
//! Withdraw, Edit and Send now and Shift+Tab onto its newest row, and the start screen's recent sessions and its box
//! moving under the transcript at the first send.

use std::sync::Arc;

use ccm_core::FakeBackend;
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatCommand, PromptId};
use ccm_ui::State;
use rune::{Key, Runtime};

use super::click_in;
use super::{box_text, count, enter, hosted, row, show, withdrawn};
use crate::support::{SHIFT, click, elements, focused, press, runtime_on, settle, sid, type_text};
use crate::transcript::first_idle;

fn queued(rt: &Runtime<State>) -> Vec<PromptId> {
    rt.state.chat().map(|c| c.queued().map(|p| p.prompt.clone()).collect()).unwrap_or_default()
}

#[test]
fn the_one_button_acts_as_the_role_it_shows() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    show(&mut rt, &sid(first_idle()));
    assert_eq!(elements(&rt).label("chat-action"), Some("Send (Enter)"));
    type_text(&mut rt, "Hello there.");
    click(&mut rt, "chat-action");
    assert_eq!(super::sends(&backend), ["Hello there."]);
    assert_eq!(box_text(&rt), "", "the press sent the box");
    assert_eq!(focused(&rt).as_deref(), Some("composer"), "and left the caret in it");

    let Some(busy) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&busy));
    let id = hosted(&rt);
    show(&mut rt, &id);
    assert_eq!(elements(&rt).label("chat-action"), Some("Stop (Esc)"), "a running turn and an empty box");
    type_text(&mut rt, "Later.");
    assert_eq!(elements(&rt).label("chat-action"), Some("Queue (Enter)"));
    rt.update(|s, _| s.chat.draft.replace_text(""));
    rt.frame(0.0);
    click(&mut rt, "chat-action");
    assert_eq!(count(&busy, |c| matches!(c, ChatCommand::Stop)), 1);
}

#[test]
fn the_queue_trays_rows_withdraw_and_edit_by_pointer_and_shift_tab_lands_on_the_newest() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    let rows = queued(&rt);
    assert_eq!(rows.len(), 3);
    let tree = elements(&rt);
    assert!(rows.iter().all(|p| tree.has(&row(p))), "a row per queued prompt");
    assert_eq!(tree.text_in(&row(&rows[0]), "queued-label"), Some("Queued"));

    press(&mut rt, Key::Tab, SHIFT);
    assert_eq!(focused(&rt), Some(row(&rows[2])), "Shift+Tab lands on the newest row");

    click_in(&mut rt, &row(&rows[2]), "queued-withdraw");
    assert_eq!(withdrawn(&backend), [rows[2].clone()]);
    click_in(&mut rt, &row(&rows[0]), "queued-edit");
    assert_eq!(withdrawn(&backend), [rows[2].clone(), rows[0].clone()]);
    super::settled(&backend, &mut rt, &id);
    settle(&mut rt);
    assert!(box_text(&rt).starts_with("Then run the linter."), "Edit put its text in the box: {:?}", box_text(&rt));
    assert!(!box_text(&rt).contains("Then add a changelog entry."), "Withdraw keeps its text for ↑, out of the box");
}

#[test]
fn send_now_on_the_first_queued_row_stops_the_reply_so_the_queue_runs() {
    let Some(backend) = FakeBackend::scenario("queued-three").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    let id = hosted(&rt);
    show(&mut rt, &id);
    let send_now = rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("queued-send-now")).count();
    assert_eq!(send_now, 1, "only the first row offers Send now");
    let first = queued(&rt).first().map(row).unwrap_or_default();
    click_in(&mut rt, &first, "queued-send-now");
    assert_eq!(count(&backend, |c| matches!(c, ChatCommand::SendNow { prompt: None })), 1);
}

#[test]
fn the_start_screen_opens_a_recent_session_and_gives_way_to_the_transcript_at_the_first_send() {
    let Some(backend) = FakeBackend::scenario("chat-start").map(Arc::new) else { panic!("no scenario") };
    let mut rt = runtime_on(Arc::clone(&backend));
    rt.update(|s, _| s.new_session(Provider::Claude, "/fake/code/web-app"));
    settle(&mut rt);
    let tree = elements(&rt);
    assert_eq!(tree.text_in("start-branch", "value"), Some("feature/chat-pane"));
    let recent: Vec<_> = rt.elements().into_iter().filter_map(|e| e.key.filter(|k| k.starts_with("recent:"))).collect();
    assert_eq!(recent.len(), 5, "the folder's five latest: {recent:?}");
    assert_eq!(box_text(&rt), "Add a Retry button to the error notice", "the folder's parked draft");

    click(&mut rt, "composer");
    enter(&mut rt);
    settle(&mut rt);
    let tree = elements(&rt);
    assert!(!tree.has("start-screen") && tree.has("dock") && tree.has("transcript-scroll"), "the box moved under the transcript");

    rt.update(|s, _| s.new_session(Provider::Claude, "/fake/code/web-app"));
    settle(&mut rt);
    let first = recent[0].clone();
    click(&mut rt, &first);
    assert_eq!(rt.state.active_id().map(|id| format!("recent:{id}")), Some(first), "a recent row opens its session");
}
