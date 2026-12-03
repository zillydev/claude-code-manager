//! The close and quit guards and deep links, through the very `fn`s `ccm_ui::app` registers as
//! `on_close_request`, `on_quit_request`, `on_close` and `on_open_url`. Rune's in-process `Runtime`
//! keeps no App hooks, so the binary's `--script` walks cover Rune delivering them.

use ccm_core::fake::SESSION_IDS;
use ccm_ui::state::{close_request, on_close, open_url, quit_request};
use ccm_ui::{LinkOutcome, State};
use rune::{CloseResponse, QuitResponse, Runtime};

use crate::support::{elements, runtime};

fn close(rt: &mut Runtime<State>) -> Option<CloseResponse> {
    let mut response = None;
    rt.update(|s, tx| response = Some(close_request(s, tx)));
    rt.frame(0.0);
    response
}

#[test]
fn an_idle_window_closes() {
    let mut rt = runtime("idle");
    assert_eq!(close(&mut rt), Some(CloseResponse::Close));
    assert!(!elements(&rt).has("close-notice"));
}

#[test]
fn a_window_hosting_a_running_session_defers_its_close_and_says_why() {
    let mut rt = runtime("busy");
    assert_eq!(close(&mut rt), Some(CloseResponse::Defer));
    assert_eq!(elements(&rt).text_in("close-notice", "text"), Some("Close blocked: 1 session running"));
}

#[test]
fn quit_waits_on_a_running_session_and_not_on_idle_ones() {
    for (name, expected) in [("idle", QuitResponse::Quit), ("busy", QuitResponse::Defer)] {
        let mut rt = runtime(name);
        let mut response = None;
        rt.update(|s, tx| response = Some(quit_request(s, tx)));
        assert_eq!(response, Some(expected), "{name}");
    }
}

#[test]
fn shutdown_reaches_the_backend() {
    let backend = std::sync::Arc::new(ccm_core::FakeBackend::new());
    let mut rt = crate::support::runtime_on(std::sync::Arc::clone(&backend));
    assert_eq!(backend.sent(), [ccm_core::Command::LoadSessions], "setup asked for the list once");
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
    rt.frame(0.0);
    assert_eq!(elements(&rt).text("window-keys"), Some("Open: window#2"), "the header lists what is still open");
}

#[test]
fn a_session_link_selects_its_session() {
    let mut rt = runtime("idle");
    let url = format!("claude-code-manager://session/{}", SESSION_IDS[2]);
    rt.update(|s, tx| open_url(s, &url, tx));
    rt.frame(0.0);
    assert_eq!(rt.state.selected().map(|r| r.id.to_string()).as_deref(), Some(SESSION_IDS[2]));
    assert_eq!(elements(&rt).text_in("deep-link", "text"), Some(format!("Opened session {}", SESSION_IDS[2])).as_deref());
}

#[test]
fn any_other_link_is_refused_and_shown() {
    let mut rt = runtime("idle");
    rt.update(|s, tx| open_url(s, "ccm://settings/x", tx));
    rt.frame(0.0);
    assert!(matches!(rt.state.link(), Some(LinkOutcome::Refused(_))));
    assert_eq!(rt.state.selected(), None);
    assert_eq!(
        elements(&rt).text_in("deep-link", "text"),
        Some("Link refused: ccm://settings/x: no claude-code-manager:// route \"settings\"")
    );
}
