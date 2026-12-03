//! Several windows over one `Shared`: ⌘N opens a handle through `rune::open_window` (in process no event loop runs, so
//! it is never bound, has no native window and nothing panics), every window has its own state, and each tells the
//! backend's router when it opened, listens, shows a session, is focused and closes. Whether Rune focuses a window or
//! reports its number is a real-window check, not one these tests make.

use std::sync::Arc;

use ccm_core::fake::SESSION_IDS;
use ccm_core::{Command, FakeBackend};
use ccm_ui::state::{Tab, on_close};

use crate::support::{click, cmd, elements, escape, frames, runtime, runtime_on, second_window, sent, sid, start_host};

#[test]
fn cmd_n_opens_a_handle_keyed_by_the_next_nonce() {
    let mut rt = runtime("idle");
    cmd(&mut rt, 'n');
    let keys: Vec<String> = rt.state.open_window_keys().iter().map(ToString::to_string).collect();
    assert_eq!(keys, ["main#1", "window#2"]);
    let Some(second) = rt.state.open_window_keys().pop() else { panic!("two windows") };
    assert!(rt.state.shared().has_handle(&second), "the registry holds the new window's handle");
    assert_eq!(rt.state.shared().window_number(&second), None, "an unbound handle has no native number");
    cmd(&mut rt, '4');
    assert_eq!(elements(&rt).label("open-head"), Some("0 open, 2 windows"), "the Open tab counts both");
    // headless_runtime never runs on_ready, so the first window has no native handle.
    assert_eq!(rt.state.shared().window_number(rt.state.key()), None);
}

#[test]
fn each_new_window_gets_a_fresh_nonce() {
    let mut rt = runtime("idle");
    let mut keys = Vec::new();
    rt.update(|s, _| keys = (0..3).map(|_| s.open_window().to_string()).collect());
    assert_eq!(keys, ["window#2", "window#3", "window#4"]);
}

#[test]
fn an_other_window_card_brings_its_window_forward() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    let (_, mut second) = second_window(&rt, None);
    let (third, mut other) = second_window(&rt, None);
    let theirs = sid(SESSION_IDS[2]);
    start_host(&backend, &theirs, &third);
    frames(&mut [&mut rt, &mut second, &mut other]);
    cmd(&mut rt, '4');
    assert_eq!(elements(&rt).label("open-head"), Some("1 open, 3 windows"));
    click(&mut rt, &format!("host:{theirs}"));
    assert_eq!(rt.state.shared().focus_asked().map(|k| k.to_string()).as_deref(), Some("window#3"));
}

#[test]
fn a_native_window_number_reaches_the_router_once() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    let key = rt.state.key().clone();
    rt.state.shared().set_window_number_for_test(&key, 42);
    rt.frame(0.0);
    rt.frame(0.0);
    let numbered = sent(&backend, |c| match c {
        Command::WindowOpened { key: k, window_number } if k == key.to_string() => Some(window_number),
        _ => None,
    });
    assert_eq!(numbered, [None, Some(42)], "opened at setup, then its number once the OS gave one");
}

#[test]
fn two_windows_keep_their_own_tab_selection_and_overlays() {
    let mut main = runtime("idle");
    let (key, mut other) = second_window(&main, None);
    assert_eq!(key.to_string(), "window#2");
    assert_eq!(other.state.rows().len(), SESSION_IDS.len(), "the second window reads the shared catalog");
    cmd(&mut main, '2');
    click(&mut other, &format!("session:{}", SESSION_IDS[1]));
    cmd(&mut main, ',');
    assert_eq!((main.state.sidebar.tab, other.state.sidebar.tab), (Tab::Bookmarks, Tab::Sessions));
    assert_eq!(main.state.active_id(), None);
    assert_eq!(other.state.active_id().map(ToString::to_string).as_deref(), Some(SESSION_IDS[1]));
    assert!(elements(&main).has("settings") && !elements(&other).has("settings"), "Settings opened in one window only");
    escape(&mut other);
    assert!(elements(&main).has("settings"), "the other window's Escape leaves this window's stack alone");
    escape(&mut main);
    assert!(!elements(&main).has("settings"));
}

#[test]
fn a_window_announces_its_life_to_the_router() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    let main = "main#1".to_owned();
    let lifecycle = |c: Command| match c {
        Command::WindowOpened { .. }
        | Command::WindowListening { .. }
        | Command::WindowShows { .. }
        | Command::WindowFocused { .. }
        | Command::WindowClosed { .. } => Some(c),
        _ => None,
    };
    assert_eq!(
        sent(&backend, lifecycle),
        [Command::WindowOpened { key: main.clone(), window_number: None }, Command::WindowListening { key: main.clone() }],
        "opened at setup, listening once the view mounted"
    );
    let row = format!("session:{}", SESSION_IDS[0]);
    click(&mut rt, &row);
    click(&mut rt, &row);
    rt.window_focus(true);
    rt.frame(0.0);
    rt.update(on_close);
    assert_eq!(
        sent(&backend, lifecycle)[2..],
        [
            Command::WindowShows { key: main.clone(), session: Some(sid(SESSION_IDS[0])) },
            Command::WindowFocused { key: main.clone() },
            Command::WindowClosed { key: main },
        ]
    );
}

#[test]
fn a_window_opened_for_a_session_says_it_shows_it() {
    let backend = Arc::new(FakeBackend::new());
    let main = runtime_on(Arc::clone(&backend));
    let (_, other) = second_window(&main, Some(sid(SESSION_IDS[2])));
    let key = "window#2".to_owned();
    let windows = |c: Command| match &c {
        Command::WindowOpened { key: k, .. } | Command::WindowListening { key: k } | Command::WindowShows { key: k, .. } => {
            (*k == key).then_some(c)
        }
        _ => None,
    };
    assert_eq!(
        sent(&backend, windows),
        [
            Command::WindowOpened { key: key.clone(), window_number: None },
            Command::WindowShows { key: key.clone(), session: Some(sid(SESSION_IDS[2])) },
            Command::WindowListening { key: key.clone() },
        ]
    );
    assert_eq!(elements(&other).text("session-name"), Some("Discovery cache profile"));
}
