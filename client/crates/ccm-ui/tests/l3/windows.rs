//! Several windows over one `Shared`: ⌘N opens a handle through `rune::open_window` (in process no event loop runs, so
//! it is never bound, has no native window and nothing panics), every window has its own state, and the backend's
//! router learns what each shows (a link for a session goes to the window opened for it). Whether Rune focuses a window
//! or reports its number is a real-window check, not one these tests make.

use ccm_core::{Backend, Command};
use ccm_domain::SessionState::Idle;
use ccm_ui::state::Tab;

use crate::support::{Replay, Seed, TestApp, click, cmd, elements, escape, frames};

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
