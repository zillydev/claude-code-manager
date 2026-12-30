//! The list groups sessions by status (waiting, unread, running, then the rest) before the sort orders each group, as
//! drawn; a host changing state moves its row at once, and an unread session opened stays among the unread while read.

use ccm_domain::backend::chat::RunState;
use ccm_domain::{SessionRow, SessionState};
use ccm_ui::WindowShell;
use ccm_ui::list::filter::last_turn_ms;
use ccm_ui::list::{Column, Sort};
use rune::Runtime;

use crate::chat::{enter, past_dwell};
use crate::support::{TALL, TestApp, busy, click, elements, every_status, inbox, settle, snap, type_text};
use crate::test_app::Replay;

const WAITING: &str = "waiting for you";

/// Each drawn row's id and status label, top to bottom; `TALL` draws every listed row.
fn drawn(rt: &Runtime<WindowShell>) -> Vec<(String, String)> {
    let tree = elements(rt);
    let label = |id: &str| tree.label_in(&format!("session:{id}"), "status").unwrap_or_default().to_owned();
    tree.session_rows().into_iter().map(|id| (id.clone(), label(&id))).collect()
}

fn rank(status: &str) -> usize {
    ["waiting for you", "unread", "running", "idle"].iter().position(|s| *s == status).unwrap_or_else(|| panic!("status {status:?}"))
}

/// Where fixture `name`'s row is drawn.
fn at(app: &TestApp, name: &str) -> usize {
    let id = app.id(name);
    drawn(&app.rt).iter().position(|(row, _)| row == id).unwrap_or_else(|| panic!("{name} not drawn"))
}

fn status_of(app: &TestApp, name: &str) -> String {
    let id = app.id(name);
    drawn(&app.rt).into_iter().find(|(row, _)| row == id).map(|(_, s)| s).unwrap_or_default()
}

/// The idle rows' ids as drawn, and as `key` orders them.
fn idle_order<K: Ord>(rt: &Runtime<WindowShell>, key: impl Fn(&SessionRow) -> K) -> (Vec<String>, Vec<String>) {
    let idle: Vec<String> = drawn(rt).into_iter().filter(|(_, s)| s == "idle").map(|(id, _)| id).collect();
    let mut by_key: Vec<&SessionRow> = rt.state.session().rows().iter().filter(|r| idle.contains(&r.id.to_string())).collect();
    by_key.sort_by_key(|r| key(r));
    (idle, by_key.into_iter().map(|r| r.id.to_string()).collect())
}

#[test]
fn rows_run_waiting_unread_running_then_the_rest_each_in_the_sorts_order() {
    let mut app = every_status(inbox().size(TALL));
    settle(&mut app.rt);
    let rows = drawn(&app.rt);
    let ranks: Vec<usize> = rows.iter().map(|(_, s)| rank(s)).collect();
    assert!(ranks.is_sorted(), "grouped by status: {rows:?}");
    let firsts: Vec<&str> = rows.iter().take(3).map(|(_, s)| s.as_str()).collect();
    assert_eq!(firsts, [WAITING, "unread", "running"]);
    snap(&mut app.rt, TALL, "sidebar-status-groups");
    let (idle, newest_first) = idle_order(&app.rt, |r| std::cmp::Reverse(last_turn_ms(r)));
    assert_eq!(idle, newest_first, "the rest, newest first");
    for descending in [true, false] {
        click(&mut app.rt, Column::Title.key());
        if app.rt.state.session().sort.descending != descending {
            click(&mut app.rt, Column::Title.key());
        }
        settle(&mut app.rt);
        assert_eq!(app.rt.state.session().sort, Sort { column: Column::Title, descending });
        let rows = drawn(&app.rt);
        assert!(rows.iter().map(|(_, s)| rank(s)).is_sorted(), "still grouped under a title sort: {rows:?}");
        let tree = elements(&app.rt);
        let title = |id: &String| tree.text_in(&format!("session:{id}"), "title").unwrap_or_default().to_lowercase();
        let titles: Vec<String> = rows.iter().filter(|(_, s)| s == "idle").map(|(id, _)| title(id)).collect();
        let mut want = titles.clone();
        want.sort();
        if descending {
            want.reverse();
        }
        assert_eq!(titles, want, "the rest by title, descending {descending}");
    }
}

#[test]
fn a_host_moves_its_row_between_groups_as_its_state_changes() {
    let seed = inbox().size(TALL).copied().replay("inbox/dark", Replay::new("claude-wire/question"));
    let mut app = busy(seed, "inbox/login");
    assert_eq!((status_of(&app, "inbox/login"), at(&app, "inbox/login")), ("running".to_owned(), 0), "idle to running: it rises");
    app.send("inbox/dark", "Which one?");
    app.until_host("inbox/dark", SessionState::AwaitingInput);
    settle(&mut app.rt);
    assert_eq!(status_of(&app, "inbox/dark"), WAITING);
    assert_eq!((at(&app, "inbox/dark"), at(&app, "inbox/login")), (0, 1), "a question waits above the running turn");
    app.release("end");
    app.until_host("inbox/login", SessionState::Idle);
    settle(&mut app.rt);
    assert_eq!(status_of(&app, "inbox/login"), "idle", "a reply to this window's own prompt reads as read");
    let (idle, newest_first) = idle_order(&app.rt, |r| std::cmp::Reverse(last_turn_ms(r)));
    assert_eq!(idle, newest_first, "running to idle: it drops among the rest, newest first");
    assert!(at(&app, "inbox/store") > 1, "store starts among the rest");
    app.advance_clock(60_000);
    app.land_turn("inbox/store");
    assert_eq!(status_of(&app, "inbox/store"), "unread");
    assert_eq!((at(&app, "inbox/dark"), at(&app, "inbox/store")), (0, 1), "an unread reply rises under the question");
    assert!(drawn(&app.rt).iter().skip(2).all(|(_, s)| s == "idle"), "the rest below it");
}

#[test]
fn the_open_session_keeps_its_place_while_read_and_settles_once_another_opens() {
    let mut app = every_status(inbox().size(TALL));
    settle(&mut app.rt);
    let unread_at = at(&app, "inbox/notes");
    assert_eq!(status_of(&app, "inbox/notes"), "unread");
    let notes = app.row("inbox/notes");
    click(&mut app.rt, &notes);
    settle(&mut app.rt);
    assert_eq!(status_of(&app, "inbox/notes"), "idle", "opening it reads it");
    assert_eq!(at(&app, "inbox/notes"), unread_at, "but its row stays under the pointer");
    app.advance_clock(60_000);
    app.land_turn("inbox/store");
    assert_eq!(status_of(&app, "inbox/store"), "unread", "a background turn relists");
    assert!(at(&app, "inbox/notes") < at(&app, "inbox/login"), "the open row stays among the unread, above the running one");
    let tokens = app.row("inbox/tokens");
    click(&mut app.rt, &tokens);
    settle(&mut app.rt);
    assert!(at(&app, "inbox/notes") > at(&app, "inbox/login"), "another opened: the read row settles among the rest");
    let rows = drawn(&app.rt);
    assert!(rows.iter().map(|(_, s)| rank(s)).is_sorted(), "{rows:?}");
}

#[test]
fn a_resort_settles_the_open_session_into_its_true_group() {
    let mut app = every_status(inbox().size(TALL));
    let notes = app.row("inbox/notes");
    click(&mut app.rt, &notes);
    settle(&mut app.rt);
    assert!(at(&app, "inbox/notes") < at(&app, "inbox/login"), "held among the unread while read");
    click(&mut app.rt, Column::Updated.key());
    settle(&mut app.rt);
    assert!(at(&app, "inbox/notes") > at(&app, "inbox/login"), "a new sort settles it among the rest");
    let rows = drawn(&app.rt);
    assert!(rows.iter().map(|(_, s)| rank(s)).is_sorted(), "{rows:?}");
}

#[test]
fn a_session_read_in_another_window_leaves_the_unread_group_here() {
    let mut app = every_status(inbox().size(TALL));
    let (_, mut other) = app.second_window(None);
    other.frame(0.0);
    let notes = app.id("inbox/notes").to_owned();
    let place = |rt: &Runtime<WindowShell>| drawn(rt).iter().position(|(id, _)| *id == notes);
    let login = app.id("inbox/login").to_owned();
    let login_at = |rt: &Runtime<WindowShell>| drawn(rt).iter().position(|(id, _)| *id == login);
    assert!(place(&other) < login_at(&other), "unread above the running row in the other window");
    let row = app.row("inbox/notes");
    click(&mut app.rt, &row);
    app.pump_with(&mut [&mut other], "read in the other window", |_, others| {
        drawn(others[0]).iter().any(|(id, s)| *id == notes && s == "idle")
    });
    settle(&mut other);
    assert!(place(&other) > login_at(&other), "read elsewhere: it settles among the rest here");
    assert!(drawn(&other).iter().map(|(_, s)| rank(s)).is_sorted(), "{:?}", drawn(&other));
}

/// `inbox` on a copy, `inbox/dark` hosting the recorded question and `inbox/notes` holding a reply nobody read.
fn question_under_unread() -> TestApp {
    let mut app = inbox().size(TALL).copied().replay("inbox/dark", Replay::new("claude-wire/question")).start();
    app.advance_clock(60_000);
    app.land_turn("inbox/notes");
    assert_eq!(status_of(&app, "inbox/notes"), "unread");
    app
}

#[test]
fn an_open_session_that_asks_a_question_rises_to_the_top_at_once() {
    let mut app = question_under_unread();
    assert!(at(&app, "inbox/dark") > at(&app, "inbox/notes"), "idle, under the unread reply");
    crate::transcript::open(&mut app, "inbox/dark");
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Which one?");
    enter(&mut app.rt);
    app.until_host("inbox/dark", SessionState::AwaitingInput);
    settle(&mut app.rt);
    assert_eq!(status_of(&app, "inbox/dark"), WAITING);
    assert_eq!((at(&app, "inbox/dark"), at(&app, "inbox/notes")), (0, 1), "open, and still above the unread reply");
}

#[test]
fn an_open_question_once_answered_drops_among_the_rest_at_once() {
    let mut app = question_under_unread();
    app.send("inbox/dark", "Which one?");
    app.until_host("inbox/dark", SessionState::AwaitingInput);
    settle(&mut app.rt);
    assert_eq!((at(&app, "inbox/dark"), at(&app, "inbox/notes")), (0, 1), "waiting, above the unread reply");
    crate::transcript::open(&mut app, "inbox/dark");
    app.pump_until("the card", |rt| rt.find("card-option-0").is_some());
    past_dwell(&mut app);
    click(&mut app.rt, "card-option-0");
    app.until_host("inbox/dark", SessionState::Idle);
    settle(&mut app.rt);
    assert_eq!(status_of(&app, "inbox/dark"), "idle");
    assert!(at(&app, "inbox/dark") > at(&app, "inbox/notes"), "answered: it leaves the top for the rest though still open");
    assert!(drawn(&app.rt).iter().map(|(_, s)| rank(s)).is_sorted(), "{:?}", drawn(&app.rt));
}

#[test]
fn a_reply_read_as_its_window_comes_to_the_front_keeps_its_place() {
    let mut app = every_status(inbox().size(TALL));
    crate::transcript::open(&mut app, "inbox/store");
    app.rt.window_focus(false);
    app.advance_clock(60_000);
    app.land_turn("inbox/store");
    assert_eq!(status_of(&app, "inbox/store"), "unread", "a reply landing behind another app stays unread");
    let unread_at = at(&app, "inbox/store");
    assert!(unread_at < at(&app, "inbox/login"), "among the unread, above the running row");
    app.rt.window_focus(true);
    let store = app.id("inbox/store").to_owned();
    app.pump_until("read on focus", |rt| drawn(rt).iter().any(|(id, s)| *id == store && s == "idle"));
    assert_eq!(at(&app, "inbox/store"), unread_at, "read as the window comes forward, it stays put");
}

fn draft_in_open_unread_session() -> TestApp {
    let mut app = every_status(inbox().size(TALL).replay("inbox/notes", Replay::new("claude-wire/turn-reply")));
    crate::transcript::open(&mut app, "inbox/notes");
    assert!(at(&app, "inbox/notes") < at(&app, "inbox/login"), "read, held among the unread");
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "And then?");
    app
}

fn assert_released(mut app: TestApp, picture: &str) {
    app.until_host("inbox/notes", SessionState::Idle);
    settle(&mut app.rt);
    assert_eq!(status_of(&app, "inbox/notes"), "idle");
    assert_eq!(status_of(&app, "inbox/login"), "running");
    snap(&mut app.rt, TALL, picture);
    assert!(at(&app, "inbox/notes") > at(&app, "inbox/login"), "sending the prompt must release the row even without a running frame");
}

#[test]
fn a_prompt_to_the_open_unread_session_lets_it_go_once_its_turn_ends() {
    let mut app = draft_in_open_unread_session();
    enter(&mut app.rt);
    assert_released(app, "sidebar-turn-ended");
}

#[test]
fn a_turn_entirely_between_frames_also_releases_the_open_unread_session() {
    let mut app = draft_in_open_unread_session();
    between_frames(&mut app, enter);
    assert_released(app, "sidebar-turn-between-frames");
}

#[test]
fn a_turn_another_window_sends_between_frames_releases_the_unread_session_held_here() {
    let mut app = draft_in_open_unread_session();
    let (_, mut other) = app.second_window(Some(app.sid("inbox/notes")));
    let opened = |rt: &Runtime<WindowShell>| rt.state.session().transcript_view().rows().len() > 1;
    app.pump_with(&mut [&mut other], "notes open in the other window", |_, others| opened(others[0]));
    settle(&mut other);
    click(&mut other, "composer");
    type_text(&mut other, "And then?");
    between_frames(&mut app, |_| enter(&mut other));
    assert_released(app, "sidebar-turn-from-another-window");
}

#[test]
fn a_turn_from_outside_the_app_releases_the_open_unread_session() {
    let mut app = every_status(inbox().size(TALL));
    crate::transcript::open(&mut app, "inbox/notes");
    assert!(at(&app, "inbox/notes") < at(&app, "inbox/login"), "read, held among the unread");
    app.advance_clock(60_000);
    app.land_turn("inbox/notes");
    settle(&mut app.rt);
    assert_eq!(status_of(&app, "inbox/notes"), "idle", "the reply is read as it lands in the focused window");
    assert!(at(&app, "inbox/notes") > at(&app, "inbox/login"), "a turn no window saw running still lets the row go");
}

/// `send` presses Enter, then the whole replayed turn folds before `app`'s window draws again, so it never sees a
/// running host.
fn between_frames(app: &mut TestApp, send: impl FnOnce(&mut Runtime<WindowShell>)) {
    let notes = app.sid("inbox/notes");
    let shared = std::sync::Arc::clone(app.rt.state.shared());
    shared.hold_events_for_test(true);
    send(&mut app.rt);
    shared.hold_events_for_test(false);
    let ended = ccm_core::timing::poll_until(crate::test_app::NEVER, || {
        shared.absorb_checking(None);
        shared.chat_now(&notes).is_some_and(|chat| chat.live.has_ended() && chat.run == RunState::Idle)
    });
    assert!(ended, "the replay must finish before the next sidebar frame");
}
