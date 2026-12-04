//! The close and quit guards through the very `fn`s `ccm_ui::app` registers as `on_close_request`, `on_quit_request` and
//! `on_close`, deciding by `Backend::guard`: a blocked close draws a dialog naming what runs, whose "anyway" asks Rune to
//! close or quit (`rt.shell_request`) and whose Cancel and Escape dismiss it. Rune's in-process `Runtime` keeps no App
//! hooks, so the binary's `--script` walks cover Rune delivering them.

use std::sync::Arc;

use ccm_core::fake::SESSION_IDS;
use ccm_core::{Command, FakeBackend};
use ccm_domain::backend::{ComposerCommand, MetaCommand};
use ccm_ui::State;
use ccm_ui::state::{close_request, on_close, quit_request};
use rune::{CloseResponse, QuitResponse, Runtime, Shell};

use crate::support::{click, cmd, elements, escape, focused, frames, runtime, runtime_on, second_window};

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
    let mut rt = runtime("idle");
    assert_eq!(close(&mut rt), Some(CloseResponse::Close));
    assert!(!elements(&rt).has("guard"));
}

#[test]
fn a_window_owning_a_running_host_defers_and_its_dialog_names_the_session() {
    let mut rt = runtime("busy");
    assert_eq!(close(&mut rt), Some(CloseResponse::Defer));
    let tree = elements(&rt);
    assert_eq!(tree.text("guard-title"), Some("Close this window?"));
    assert_eq!(tree.text("guard-summary"), Some("1 session running"));
    let blocked = format!("blocked:{}", SESSION_IDS[0]);
    assert_eq!(tree.text_in(&blocked, "name"), Some("Fix the flaky login test"));
    assert_eq!(tree.text_in(&blocked, "doing"), Some("running"));
    assert_eq!(tree.label_in(&blocked, "provider"), Some("claude"), "named by its CLI's mark");
    assert_eq!(tree.texts_under("guard-confirm"), ["Close anyway"]);
    assert_eq!(focused(&rt).as_deref(), Some("guard-cancel"), "Cancel is focused, so Return keeps the window");
}

#[test]
fn escape_and_cancel_dismiss_the_dialog_and_nothing_closes() {
    let mut rt = runtime("busy");
    close(&mut rt);
    escape(&mut rt);
    assert!(!elements(&rt).has("guard"), "Escape closed the dialog");
    close(&mut rt);
    click(&mut rt, "guard-cancel");
    assert!(!elements(&rt).has("guard"), "Cancel closed the dialog");
    assert_eq!(rt.shell_request, None);
}

#[test]
fn close_anyway_closes_the_window_without_asking_again() {
    let mut rt = runtime("busy");
    close(&mut rt);
    click(&mut rt, "guard-confirm");
    assert_eq!(rt.shell_request, Some(Shell::Close));
    assert!(!elements(&rt).has("guard"));
}

#[test]
fn a_window_that_owns_no_busy_host_closes_while_another_ones_runs() {
    let main = runtime("busy");
    let (_, mut other) = second_window(&main, None);
    assert_eq!(close(&mut other), Some(CloseResponse::Close), "the running host is main#1's");
}

#[test]
fn quit_waits_on_any_busy_host_and_quit_anyway_quits() {
    let mut idle = runtime("idle");
    assert_eq!(quit(&mut idle), Some(QuitResponse::Quit));
    let mut busy = runtime("busy");
    assert_eq!(quit(&mut busy), Some(QuitResponse::Defer));
    assert_eq!(elements(&busy).text("guard-title"), Some("Quit Claude Code Manager?"));
    click(&mut busy, "guard-confirm");
    assert_eq!(busy.shell_request, Some(Shell::Quit));
}

#[test]
fn a_blocked_quit_asks_in_the_window_focused_last() {
    let mut main = runtime("busy");
    let (_, mut other) = second_window(&main, None);
    other.window_focus(true);
    other.frame(0.0);
    assert_eq!(quit(&mut main), Some(QuitResponse::Defer));
    frames(&mut [&mut main, &mut other]);
    assert!(!elements(&main).has("guard"), "the window asked to quit is not the one focused last");
    assert_eq!(elements(&other).text("guard-title"), Some("Quit Claude Code Manager?"));
}

#[test]
fn shutdown_reaches_the_backend() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    let window = |c: &Command| matches!(c, Command::WindowOpened { .. } | Command::WindowListening { .. });
    let loads: Vec<Command> = backend.sent().into_iter().filter(|c| !window(c)).collect();
    let composer = Command::Composer(ComposerCommand::Load);
    assert_eq!(loads, [Command::LoadSessions, Command::LoadSettings, Command::Meta(MetaCommand::Load), composer], "setup asked once");
    rt.update(|s, _| s.shutdown());
    assert!(backend.is_shut_down());
}

#[test]
fn a_closed_window_gives_its_key_back() {
    let mut rt = runtime("idle");
    rt.update(|s, _| {
        s.open_window();
    });
    rt.update(on_close);
    let keys: Vec<String> = rt.state.open_window_keys().iter().map(ToString::to_string).collect();
    assert_eq!(keys, ["window#2"]);
    cmd(&mut rt, '4');
    assert_eq!(elements(&rt).label("open-head"), Some("0 open, 1 window"), "the Open tab counts what is still open");
}
