//! Window close, application quit and the exact sessions the user agreed to stop.

use ccm_domain::CloseDecision;
use ccm_ui::WindowShell;
use ccm_ui::state::{close_request, on_close, quit_request};
use rune::{CloseResponse, Key, Mods, QuitResponse, Runtime, Shell};

use crate::support::{Seed, TestApp, busy, click, cmd, elements, escape, focused, frames, press};

fn running() -> TestApp {
    busy(Seed::new(), "inbox/login")
}

fn close(rt: &mut Runtime<WindowShell>) -> Option<CloseResponse> {
    let mut response = None;
    rt.update(|s, tx| response = Some(close_request(s, tx)));
    rt.frame(0.0);
    response
}

fn quit(rt: &mut Runtime<WindowShell>) -> Option<QuitResponse> {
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
fn the_last_window_closes_silently_while_its_host_keeps_running() {
    let mut app = running();
    assert_eq!(close(&mut app.rt), Some(CloseResponse::Close));
    assert!(!elements(&app.rt).has("guard"));
    app.rt.update(on_close);
    assert!(matches!(app.backend.guard(None), CloseDecision::Block(_)));
}

#[test]
fn escape_cancel_and_press_outside_keep_the_app_open() {
    let mut app = running();
    let rt = &mut app.rt;
    for action in 0..3 {
        assert_eq!(quit(rt), Some(QuitResponse::Defer));
        match action {
            0 => escape(rt),
            1 => click(rt, "guard-cancel"),
            _ => {
                rt.pointer_down(3.0, 3.0);
                rt.pointer_up(3.0, 3.0);
                rt.frame(0.0);
            }
        }
        assert!(!elements(rt).has("guard"));
        assert_eq!(rt.shell_request, None);
    }
}

#[test]
fn quit_while_busy_defaults_to_keeping_the_listed_hosts() {
    let mut idle = TestApp::read_only();
    assert_eq!(quit(&mut idle.rt), Some(QuitResponse::Quit));
    let mut app = running();
    let title = app.listed("inbox/login").title;
    let blocked = format!("blocked:{}", app.id("inbox/login"));
    let rt = &mut app.rt;
    assert_eq!(quit(rt), Some(QuitResponse::Defer));
    let tree = elements(rt);
    assert_eq!(tree.text("guard-title"), Some("Quit Claude Code Manager?"));
    assert_eq!(tree.text("guard-summary"), Some("1 session running"));
    assert_eq!(tree.text_in(&blocked, "name"), Some(title.as_str()));
    assert_eq!(tree.texts_under("guard-stop"), ["Stop & quit"]);
    assert_eq!(tree.text("guard-consequence"), Some("They keep running in the background after you quit."));
    assert_eq!(focused(rt).as_deref(), Some("guard-confirm"));
    press(rt, Key::Enter, Mods::default());
    assert_eq!(rt.shell_request, Some(Shell::Quit));
    assert!(matches!(app.backend.guard(None), CloseDecision::Block(_)));
}

#[test]
fn shutdown_follows_the_final_window_flush() {
    let mut app = running();
    let (_, mut second) = app.second_window(None);
    app.rt.update(ccm_ui::state::on_quit);
    assert!(matches!(app.backend.guard(None), CloseDecision::Block(_)));
    second.update(ccm_ui::state::on_quit);
    assert!(ccm_core::timing::poll_until(crate::test_app::NEVER, || app.backend.guard(None) == CloseDecision::Allow));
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
        s.open_kind(ccm_domain::window::WindowKind::Session);
    });
    rt.update(on_close);
    let keys: Vec<String> = rt.state.open_window_keys().iter().map(ToString::to_string).collect();
    assert_eq!(keys, ["window#2"]);
    cmd(rt, '4');
    assert_eq!(elements(rt).label("open-head"), Some("0 open, 1 window"), "the Open tab counts what is still open");
}

#[test]
fn repeated_quit_keeps_one_prompt_until_cancel_or_owner_close() {
    let mut app = running();
    let (_, mut b) = app.second_window(None);
    let a = &mut app.rt;
    let prompts = |a: &Runtime<WindowShell>, b: &Runtime<WindowShell>| (elements(a).has("guard"), elements(b).has("guard"));
    assert_eq!(quit(a), Some(QuitResponse::Defer));
    assert_eq!(prompts(a, &b), (true, false));
    a.window_focus(false);
    b.window_focus(true);
    assert_eq!(quit(&mut b), Some(QuitResponse::Defer));
    frames(&mut [a, &mut b]);
    assert_eq!(prompts(a, &b), (true, false), "repeat quit must return to the existing prompt");
    assert_eq!(b.state.shared().focus_asked().as_ref(), Some(a.state.key()));
    click(a, "guard-cancel");
    frames(&mut [a, &mut b]);
    assert_eq!(prompts(a, &b), (false, false));
    assert_eq!(quit(&mut b), Some(QuitResponse::Defer));
    frames(&mut [a, &mut b]);
    assert_eq!(prompts(a, &b), (false, true));
    b.update(on_close);
    assert!(b.state.guard().is_none());
    assert_eq!(quit(a), Some(QuitResponse::Defer));
    assert!(elements(a).has("guard"));
}

#[test]
fn confirming_quit_releases_the_owner_and_discards_queued_repeats() {
    let mut app = running();
    let (key, mut other) = app.second_window(None);
    let main = &mut app.rt;
    assert_eq!(quit(main), Some(QuitResponse::Defer));
    main.window_focus(false);
    other.window_focus(true);
    assert_eq!(quit(&mut other), Some(QuitResponse::Defer));
    main.update(WindowShell::confirm_guard);
    frames(&mut [main, &mut other]);
    assert_eq!(main.shell_request, Some(Shell::Quit));
    assert!(!elements(main).has("guard") && !elements(&other).has("guard"));
    assert_eq!(main.state.shared().best_quit_guard_window(), Some(key));
}
