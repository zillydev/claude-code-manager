//! Several windows over one `Shared`: ⌘N opens a handle through `rune::open_window` (in process no event loop runs, so
//! it is never bound, has no native window and nothing panics), every window has its own state, and the backend's
//! router learns what each shows (a link for a session goes to the window opened for it). Whether Rune focuses a window
//! or reports its number is a real-window check, not one these tests make.

use std::time::Duration;

use ccm_core::Command;
use ccm_domain::SessionState::Idle;
use ccm_ui::state::Tab;

use crate::support::{Replay, Seed, TestApp, click, cmd, elements, escape, frames};

#[test]
fn pump_checks_an_immediate_wake_with_a_quiet_backend() {
    let mut app = TestApp::read_only();
    let checks = std::cell::Cell::new(0);
    app.rt.update(|_, tx| tx.wake_after(Duration::ZERO));
    app.pump_until("the immediate wake", |rt| {
        checks.set(checks.get() + 1);
        rt.wake_deadline().is_none()
    });
    assert_eq!(checks.get(), 2, "check the frame that arms the wake and the frame that consumes it");
}

#[test]
fn pump_observes_an_immediate_wake_before_another_windows_timer() {
    let mut app = TestApp::read_only();
    let (_, mut other) = app.second_window(None);
    app.quiet();
    let clocks = (app.rt.clock, other.clock, app.now_ms());
    app.rt.update(|_, tx| tx.wake_after(Duration::from_secs(1)));
    other.update(|_, tx| tx.wake_after(Duration::ZERO));

    app.pump_with(&mut [&mut other], "the immediate wake", |_, others| others[0].wake_deadline().is_none());
    assert_eq!((app.rt.clock, other.clock, app.now_ms()), clocks, "check the due frame before advancing to a later timer");
}

#[test]
fn cmd_n_opens_a_handle_keyed_by_the_next_nonce() {
    let mut app = TestApp::read_only();
    let rt = &mut app.rt;
    cmd(rt, 'n');
    let keys: Vec<String> = rt.state.open_window_keys().iter().map(ToString::to_string).collect();
    assert_eq!(keys, ["main#1", "window#2"]);
    let Some(second) = rt.state.open_window_keys().pop() else { panic!("two windows") };
    assert!(rt.state.shared().has_handle(&second), "the registry holds the new window's handle");
    assert_eq!(rt.state.shared().window_number(&second), None, "an unbound handle has no native number");
    cmd(rt, '4');
    assert_eq!(elements(rt).label("open-head"), Some("0 open, 2 windows"), "the Open tab counts both");
    assert_eq!(rt.state.shared().window_number(rt.state.key()), None);
}

#[test]
fn each_new_window_gets_a_fresh_nonce() {
    let mut app = TestApp::read_only();
    let mut keys = Vec::new();
    app.rt.update(|s, _| keys = (0..3).map(|_| s.open_window().to_string()).collect());
    assert_eq!(keys, ["window#2", "window#3", "window#4"]);
}

#[test]
fn an_other_window_card_brings_its_window_forward() {
    let mut app = Seed::new().replay("inbox/tokens", Replay::new("claude-wire/turn-reply")).start();
    let (_, mut second) = app.second_window(None);
    let (third, mut other) = app.second_window(None);
    app.send_in(&third, "inbox/tokens", "Go on.");
    app.until_host("inbox/tokens", Idle);
    let theirs = app.id("inbox/tokens").to_owned();
    frames(&mut [&mut app.rt, &mut second, &mut other]);
    cmd(&mut app.rt, '4');
    assert_eq!(elements(&app.rt).label("open-head"), Some("1 open, 3 windows"));
    click(&mut app.rt, &format!("host:{theirs}"));
    assert_eq!(app.rt.state.shared().focus_asked().map(|k| k.to_string()).as_deref(), Some("window#3"));
}

#[test]
fn two_windows_keep_their_own_tab_selection_and_overlays() {
    let mut app = TestApp::read_only();
    let (key, mut other) = app.second_window(None);
    let dark = app.sid("inbox/dark");
    assert_eq!(key.to_string(), "window#2");
    assert_eq!(other.state.rows().len(), app.rt.state.rows().len(), "the second window reads the shared catalog");
    let main = &mut app.rt;
    cmd(main, '2');
    click(&mut other, &format!("session:{dark}"));
    cmd(main, ',');
    assert_eq!((main.state.sidebar.tab, other.state.sidebar.tab), (Tab::Bookmarks, Tab::Sessions));
    assert_eq!(main.state.active_id(), None);
    assert_eq!(other.state.active_id(), Some(&dark));
    assert!(elements(main).has("settings") && !elements(&other).has("settings"), "Settings opened in one window only");
    escape(&mut other);
    assert!(elements(main).has("settings"), "the other window's Escape leaves this window's stack alone");
    escape(main);
    assert!(!elements(main).has("settings"));
}

#[test]
fn a_window_opened_for_a_session_shows_it_and_takes_its_links() {
    let mut app = Seed::new().start();
    let tokens = app.sid("inbox/tokens");
    let (key, mut other) = app.second_window(Some(tokens.clone()));
    assert_eq!(key.to_string(), "window#2");
    assert_eq!(other.state.active_id(), Some(&tokens));
    assert_eq!(elements(&other).text("session-name").map(str::to_owned), Some(app.listed("inbox/tokens").title));
    app.backend.send(Command::OpenUrl { url: format!("claude-code-manager://session/{tokens}") });
    app.pump_with(&mut [&mut other], "the link at the window showing it", |rt, _| rt.state.shared().focus_asked() == Some(key.clone()));
    assert_eq!(app.rt.state.active_id(), None, "the first window keeps what it showed");
}

#[test]
fn a_closed_window_is_no_longer_woken_by_the_backend() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let app = TestApp::read_only();
    let (_, mut other) = app.second_window(None);
    let wakes = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&wakes);
    // A headless runtime hands `setup` a waker that does nothing, so the window's own setup runs again with one that counts.
    other.update(|s, _| ccm_ui::state::setup(s, Arc::new(move || _ = counted.fetch_add(1, Ordering::SeqCst))));
    // `Outbox::push` wakes in the order wakers were added, so once `marker` (added last) fires every earlier one has run.
    let marker = || {
        let (tx, rx) = std::sync::mpsc::channel();
        app.backend.add_waker(Arc::new(move || _ = tx.send(())));
        app.backend.send(Command::LoadSettings);
        rx.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|e| panic!("no backend wake: {e}"));
    };
    marker();
    assert!(wakes.load(Ordering::SeqCst) > 0, "an open window is woken by the backend");
    other.update(ccm_ui::state::on_close);
    drop(other);
    let before = wakes.load(Ordering::SeqCst);
    marker();
    assert_eq!(wakes.load(Ordering::SeqCst), before, "the closed window's waker left with its slot");
}
