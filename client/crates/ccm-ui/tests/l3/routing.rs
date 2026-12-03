//! Links end to end on `FakeBackend`: the `on_open_url` hook hands the URL to the core's router, which names a window
//! by what each window told it (opened, listening, showing, focused); the window it names selects the session and is
//! asked to come forward, a link no window can take opens a new one showing it, and a refused link shows in the window
//! focused last until dismissed or another session shows. A transcript reaches the window that claimed its view, and
//! catalog events reach every window.

use std::sync::Arc;

use ccm_core::fake::SESSION_IDS;
use ccm_core::{Backend, Command, FakeBackend};
use ccm_domain::WindowKey;
use ccm_domain::backend::MetaCommand;
use ccm_ui::State;
use ccm_ui::state::{Preview, open_url};
use rune::Runtime;

use crate::support::{click, elements, frames, mounted, runtime, runtime_on, second_window, sent, sid, unmounted};

fn link(id: &str) -> String {
    format!("claude-code-manager://session/{id}")
}

/// The OS opens `url` in `rt`'s window, as Rune's `on_open_url` delivers it.
fn open(rt: &mut Runtime<State>, url: &str) {
    rt.update(|s, tx| open_url(s, url, tx));
    rt.frame(0.0);
}

#[test]
fn a_link_selects_its_session_in_the_one_window() {
    let mut rt = runtime("idle");
    open(&mut rt, &link(SESSION_IDS[2]));
    rt.frame(0.0);
    assert_eq!(rt.state.active_id().map(ToString::to_string).as_deref(), Some(SESSION_IDS[2]));
    let tree = elements(&rt);
    assert!(!tree.has("deep-link"), "the session opening says it all");
    assert_eq!(tree.text("session-name"), Some("Discovery cache profile"));
    assert_eq!(rt.state.shared().focus_asked().as_ref(), Some(rt.state.key()), "its window is asked to come forward");
}

#[test]
fn a_link_goes_to_the_window_showing_its_session() {
    let mut main = runtime("idle");
    let (_, mut other) = second_window(&main, None);
    click(&mut other, &format!("session:{}", SESSION_IDS[1]));
    open(&mut main, &link(SESSION_IDS[1]));
    frames(&mut [&mut main, &mut other]);
    assert_eq!(other.state.active_id(), Some(&sid(SESSION_IDS[1])));
    assert_eq!(main.state.shared().focus_asked().as_ref(), Some(other.state.key()), "the window showing it comes forward");
    assert_eq!(main.state.active_id(), None, "the window the hook ran in is not the one shown");
}

#[test]
fn a_link_no_open_window_can_take_opens_a_new_window_showing_it() {
    let mut rt = runtime("idle");
    // The router forgets the only window, so the link it routes names none.
    rt.state.shared().send(Command::WindowClosed { key: rt.state.key().to_string() });
    open(&mut rt, &link(SESSION_IDS[2]));
    rt.frame(0.0);
    let keys: Vec<String> = rt.state.open_window_keys().iter().map(ToString::to_string).collect();
    assert_eq!(keys, ["main#1", "window#2"]);
    let Some(opened) = rt.state.open_window_keys().pop() else { panic!("a new window") };
    assert_eq!(rt.state.shared().opened_for(&opened), Some(sid(SESSION_IDS[2])), "the new window opens showing the linked session");
    assert_eq!(rt.state.active_id(), None, "this window keeps what it showed");
}

#[test]
fn a_link_that_arrives_before_the_window_listens_waits_for_it() {
    let backend = Arc::new(FakeBackend::new());
    let rt = unmounted(Arc::clone(&backend));
    // Setup told the router the window is open; nothing mounted yet, so the link waits.
    backend.send(Command::OpenUrl { url: link(SESSION_IDS[1]) });
    let rt = mounted(rt);
    let order = sent(&backend, |c| match c {
        Command::OpenUrl { .. } => Some("link"),
        Command::WindowListening { .. } => Some("listening"),
        _ => None,
    });
    assert_eq!(order, ["link", "listening"]);
    assert_eq!(rt.state.active_id().map(ToString::to_string).as_deref(), Some(SESSION_IDS[1]), "delivered once the view mounted");
}

#[test]
fn a_refused_link_shows_in_the_window_focused_last() {
    let mut main = runtime("idle");
    let (_, mut other) = second_window(&main, None);
    other.window_focus(true);
    other.frame(0.0);
    open(&mut main, "https://example.com");
    frames(&mut [&mut main, &mut other]);
    let Some(why) = other.state.link_refused() else { panic!("not refused") };
    assert!(why.starts_with("https://example.com: "), "{why}");
    assert!(elements(&other).text_in("deep-link", "text").is_some_and(|t| t.starts_with("Link refused: https://example.com")));
    assert_eq!(main.state.link_refused(), None);
    click(&mut other, "deep-link-dismiss");
    assert!(!elements(&other).has("deep-link"), "the ✕ takes the notice away");
    open(&mut main, "https://example.com");
    frames(&mut [&mut main, &mut other]);
    assert!(elements(&other).has("deep-link"));
    click(&mut other, &format!("session:{}", SESSION_IDS[0]));
    assert!(!elements(&other).has("deep-link"), "a session shown since takes the notice away");
}

#[test]
fn a_transcript_reaches_the_window_that_claimed_its_view() {
    let mut rt = runtime("idle");
    let shared = Arc::clone(rt.state.shared());
    let view = shared.claim_view(rt.state.key());
    let other = shared.claim_view(&WindowKey::parse("window#9").unwrap_or_else(|| panic!("a key")));
    shared.send(Command::OpenTranscript { view: other, session: sid(SESSION_IDS[1]), branch: None });
    shared.send(Command::OpenTranscript { view, session: sid(SESSION_IDS[0]), branch: None });
    rt.frame(0.0);
    let Some(t) = rt.state.transcript() else { panic!("no transcript") };
    assert_eq!(t.session.as_str(), SESSION_IDS[0], "only this window's view arrives here");
    assert!(!t.turns.is_empty());
}

#[test]
fn meta_and_previews_reach_the_catalog() {
    let backend = Arc::new(FakeBackend::new());
    let mut rt = runtime_on(Arc::clone(&backend));
    let first = sid(SESSION_IDS[0]);
    let Some(rev) = rt.state.data().meta_rev else { panic!("setup loaded the meta") };
    rt.state.shared().send(Command::Meta(MetaCommand::SetAlias { session: first.clone(), alias: Some("Login race".into()) }));
    let bookmarks = rt.state.data().meta.sessions[first.as_str()].bookmarks.clone();
    rt.state.shared().send(Command::MessagePreviews { session: first.clone(), messages: bookmarks.clone() });
    rt.frame(0.0);
    let data = rt.state.data();
    assert!(data.meta_rev.is_some_and(|r| r > rev));
    assert_eq!(elements(&rt).text_in(&format!("session:{first}"), "title"), Some("Login race"), "the alias names the row at once");
    let previews = &data.previews[&first];
    assert_eq!(previews.len(), bookmarks.len());
    let Some(Preview::Ready(preview)) = previews.get(&bookmarks[0]) else { panic!("no preview of {}", bookmarks[0]) };
    assert_eq!(preview.text, "It races the session cookie.");
}
