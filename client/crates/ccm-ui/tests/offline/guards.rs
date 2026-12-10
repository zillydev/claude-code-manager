//! The close and quit guards through the very `fn`s `ccm_ui::app` registers as `on_close_request`, `on_quit_request` and
//! `on_close`, deciding by `RealBackend::guard`: a blocked close draws a dialog naming what runs, whose "anyway" asks Rune to
//! close or quit (`rt.shell_request`) and whose Cancel and Escape dismiss it. Rune's in-process `Runtime` keeps no App
//! hooks, so the binary's `--script` walks cover Rune delivering them.

use ccm_domain::CloseDecision;
use ccm_ui::State;
use ccm_ui::state::{close_request, on_close, quit_request};
use rune::{CloseResponse, QuitResponse, Runtime, Shell};

use crate::support::{Seed, TestApp, busy, click, cmd, elements, escape, focused, frames};

fn running() -> TestApp {
    busy(Seed::new(), "inbox/login")
}

fn close(rt: &mut Runtime<State>) -> Option<CloseResponse> {
    let mut response = None;
    rt.update(|s, tx| response = Some(close_request(s, tx)));
    rt.frame(0.0);
    response
}

fn quit(rt: &mut Runtime<State>) -> Option<QuitResponse> {
    let mut response = None;
    rt.update(|s, tx| response = Some(quit_request(s, tx)));
    rt.frame(0.0);
    response
}

#[test]
fn an_idle_window_closes_at_once() {
    let mut app = TestApp::read_only();
    let rt = &mut app.rt;
    assert_eq!(close(rt), Some(CloseResponse::Close));
    assert!(!elements(rt).has("guard"));
}

#[test]
fn the_last_window_with_a_running_host_defers_and_its_dialog_names_the_session() {
    let mut app = running();
    let (id, title) = (app.id("inbox/login").to_owned(), app.listed("inbox/login").title);
    let rt = &mut app.rt;
    assert_eq!(close(rt), Some(CloseResponse::Defer));
    let tree = elements(rt);
    assert_eq!(tree.text("guard-title"), Some("Close this window?"));
    assert_eq!(tree.text("guard-summary"), Some("1 session running"));
    let blocked = format!("blocked:{id}");
    assert_eq!(tree.text_in(&blocked, "name"), Some(title.as_str()));
    assert_eq!(tree.text_in(&blocked, "doing"), Some("running"));
    assert_eq!(tree.label_in(&blocked, "provider"), Some("claude"), "named by its CLI's mark");
    assert_eq!(tree.texts_under("guard-confirm"), ["Close anyway"]);
    assert_eq!(focused(rt).as_deref(), Some("guard-cancel"), "Cancel is focused, so Return keeps the window");
}

#[test]
fn escape_and_cancel_dismiss_the_dialog_and_nothing_closes() {
    let mut app = running();
    let rt = &mut app.rt;
    close(rt);
    escape(rt);
    assert!(!elements(rt).has("guard"), "Escape closed the dialog");
    close(rt);
    click(rt, "guard-cancel");
    assert!(!elements(rt).has("guard"), "Cancel closed the dialog");
    assert_eq!(rt.shell_request, None);
}

#[test]
fn close_anyway_closes_the_window_without_asking_again() {
    let mut app = running();
    let rt = &mut app.rt;
    close(rt);
    click(rt, "guard-confirm");
    assert_eq!(rt.shell_request, Some(Shell::Close));
    assert!(!elements(rt).has("guard"));
}

#[test]
fn a_window_closes_at_once_while_another_stays_open_and_its_running_host_lives_on_until_the_last_closes() {
    let mut app = running();
    let (_, mut other) = app.second_window(None);
    let main = app.rt.state.key().to_string();
    let opened = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.backend.guard(Some(&main)) == CloseDecision::Allow);
    assert!(opened, "another window open, main's ⌘W never asks: {:?}", app.backend.guard(Some(&main)));
    assert_eq!(close(&mut app.rt), Some(CloseResponse::Close), "main closes with its host running");
    app.rt.update(on_close);
    let last = other.state.key().to_string();
    let moved = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.backend.guard(Some(&last)) != CloseDecision::Allow);
    assert!(moved, "the last window guards the host main left running");
    assert!(matches!(app.backend.guard(None), CloseDecision::Block(_)), "the CLI still runs");
    assert_eq!(close(&mut other), Some(CloseResponse::Defer));
    assert_eq!(elements(&other).text("guard-title"), Some("Close this window?"));
}

#[test]
fn quit_waits_on_any_busy_host_and_quit_anyway_quits() {
    let mut idle = TestApp::read_only();
    assert_eq!(quit(&mut idle.rt), Some(QuitResponse::Quit));
    let mut app = running();
    let busy = &mut app.rt;
    assert_eq!(quit(busy), Some(QuitResponse::Defer));
    assert_eq!(elements(busy).text("guard-title"), Some("Quit Claude Code Manager?"));
    click(busy, "guard-confirm");
    assert_eq!(busy.shell_request, Some(Shell::Quit));
}

#[test]
fn a_blocked_quit_asks_in_the_window_focused_last() {
    let mut app = running();
    let (_, mut other) = app.second_window(None);
    let main = &mut app.rt;
    other.window_focus(true);
    other.frame(0.0);
    assert_eq!(quit(main), Some(QuitResponse::Defer));
    frames(&mut [main, &mut other]);
    assert!(!elements(main).has("guard"), "the window asked to quit is not the one focused last");
    assert_eq!(elements(&other).text("guard-title"), Some("Quit Claude Code Manager?"));
}

#[test]
fn shutdown_reaches_the_backend_and_stops_its_hosts() {
    let mut app = running();
    assert!(matches!(app.backend.guard(None), CloseDecision::Block(_)), "the host runs");
    app.rt.update(|s, _| s.shutdown());
    let stopped = ccm_core::timing::poll_until(crate::test_app::NEVER, || app.backend.guard(None) == CloseDecision::Allow);
    assert!(stopped, "nothing runs once the backend shut down: {:?}", app.backend.guard(None));
}

#[test]
fn a_closed_window_gives_its_key_back() {
    let mut app = TestApp::read_only();
    let rt = &mut app.rt;
    rt.update(|s, _| {
        s.open_window();
    });
    rt.update(on_close);
    let keys: Vec<String> = rt.state.open_window_keys().iter().map(ToString::to_string).collect();
    assert_eq!(keys, ["window#2"]);
    cmd(rt, '4');
    assert_eq!(elements(rt).label("open-head"), Some("0 open, 1 window"), "the Open tab counts what is still open");
}
