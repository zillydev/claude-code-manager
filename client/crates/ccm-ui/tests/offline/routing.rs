//! Links end to end on `RealBackend`: the `on_open_url` hook hands the URL to the core's router, which names a window
//! by what each window told it (opened, listening, showing, focused); the window it names selects the session and is
//! asked to come forward, a link no window can take opens a new one showing it, and a refused link shows in the window
//! focused last until dismissed or another session shows. A transcript reaches the window that claimed its view, and
//! catalog events reach every window.

use ccm_core::Command;
use ccm_domain::backend::MetaCommand;
use ccm_ui::WindowShell;
use ccm_ui::state::{Preview, open_url};
use rune::Runtime;

use crate::support::{Seed, TestApp, click, elements, inbox, reply};

fn link(id: &str) -> String {
    format!("claude-code-manager://session/{id}")
}

/// The OS opens `url` in `rt`'s window, as Rune's `on_open_url` delivers it.
fn open(rt: &mut Runtime<WindowShell>, url: &str) {
    rt.update(|s, tx| open_url(s, url, tx));
    rt.frame(0.0);
}

#[test]
fn a_link_selects_its_session_in_the_one_window() {
    let mut app = inbox().start();
    let tokens = app.sid("inbox/tokens");
    open(&mut app.rt, &link(tokens.as_str()));
    app.pump_until("the linked session open", |rt| rt.state.session().active_id() == Some(&tokens));
    let rt = &mut app.rt;
    let tree = elements(rt);
    assert!(!tree.has("deep-link"), "the session opening says it all");
    assert_eq!(tree.text("session-name"), Some("Tokens"));
    assert_eq!(rt.state.shared().focus_asked().as_ref(), Some(rt.state.key()), "its window is asked to come forward");
}

#[test]
fn a_link_goes_to_the_window_showing_its_session() {
    let mut app = TestApp::read_only();
    let (_, mut other) = app.second_window(None);
    let dark = app.sid("inbox/dark");
    click(&mut other, &format!("session:{dark}"));
    open(&mut app.rt, &link(dark.as_str()));
    let key = other.state.key().clone();
    app.pump_with(&mut [&mut other], "the window showing it to come forward", |main, _| {
        main.state.shared().focus_asked() == Some(key.clone())
    });
    let main = &mut app.rt;
    assert_eq!(other.state.session().active_id(), Some(&dark));
    assert_eq!(main.state.session().active_id(), None, "the window the hook ran in is not the one shown");
}

#[test]
fn a_link_no_open_window_can_take_opens_a_new_window_showing_it() {
    let mut app = TestApp::read_only();
    let tokens = app.sid("inbox/tokens");
    let rt = &mut app.rt;
    // The router forgets the only window, so the link it routes names none.
    rt.state.shared().send(Command::WindowClosed { key: rt.state.key().to_string() });
    open(rt, &link(tokens.as_str()));
    app.pump_until("the new window", |rt| rt.state.open_window_keys().len() == 2);
    let rt = &mut app.rt;
    let keys: Vec<String> = rt.state.open_window_keys().iter().map(ToString::to_string).collect();
    assert_eq!(keys, ["main#1", "window#2"]);
    let Some(opened) = rt.state.open_window_keys().pop() else { panic!("a new window") };
    assert_eq!(rt.state.shared().opened_for(&opened), Some(tokens), "the new window opens showing the linked session");
    assert_eq!(rt.state.session().active_id(), None, "this window keeps what it showed");
}

#[test]
fn a_link_that_arrives_before_the_window_listens_waits_for_it() {
    let mut app = Seed::new().unmounted().start();
    let dark = app.sid("inbox/dark");
    // Setup told the router the window is open; nothing mounted yet, so the link waits.
    app.backend.send(Command::OpenUrl { url: link(dark.as_str()) });
    app.pump_until("the link, once the view mounted", |rt| rt.state.session().active_id() == Some(&dark));
}

#[test]
fn a_refused_link_shows_in_the_window_focused_last() {
    let mut app = TestApp::read_only();
    let (_, mut other) = app.second_window(None);
    let login = app.row("inbox/login");
    other.window_focus(true);
    other.frame(0.0);
    // The backend's router answers off the UI thread: frame both windows until the refusal arrives.
    let refused = |_: &Runtime<WindowShell>, others: &[&mut Runtime<WindowShell>]| elements(others[0]).has("deep-link");
    open(&mut app.rt, "https://example.com");
    app.pump_with(&mut [&mut other], "the refusal", refused);
    let Some(why) = other.state.session().link_refused() else { panic!("not refused") };
    assert!(why.starts_with("https://example.com: "), "{why}");
    assert!(elements(&other).text_in("deep-link", "text").is_some_and(|t| t.starts_with("Link refused: https://example.com")));
    assert_eq!(app.rt.state.session().link_refused(), None);
    click(&mut other, "deep-link-dismiss");
    assert!(!elements(&other).has("deep-link"), "the ✕ takes the notice away");
    open(&mut app.rt, "https://example.com");
    app.pump_with(&mut [&mut other], "the second refusal", refused);
    click(&mut other, &login);
    assert!(!elements(&other).has("deep-link"), "a session shown since takes the notice away");
}

#[test]
fn meta_and_previews_reach_the_catalog() {
    let mut app = inbox().start();
    let first = app.sid("inbox/store");
    let Some(rev) = app.rt.state.session().data().meta_rev() else { panic!("setup loaded the meta") };
    app.rt.state.shared().send(Command::Meta(MetaCommand::SetAlias { session: first.clone(), alias: Some("Login race".into()) }));
    let bookmarks = app.rt.state.session().data().meta.sessions[first.as_str()].bookmarks.clone();
    app.rt.state.shared().send(Command::MessagePreviews { session: first.clone(), messages: bookmarks.clone() });
    let ready = |rt: &Runtime<WindowShell>| {
        rt.state.session().data().previews.get(&first).is_some_and(|p| p.values().all(|p| matches!(p, Preview::Ready(_))))
    };
    app.pump_until("the alias and the previews", |rt| ready(rt) && rt.state.session().data().meta_rev().is_some_and(|r| r > rev));
    let rt = &app.rt;
    let data = rt.state.session().data();
    assert!(data.meta_rev().is_some_and(|r| r > rev));
    assert_eq!(elements(rt).text_in(&format!("session:{first}"), "title"), Some("Login race"), "the alias names the row at once");
    let previews = &data.previews[&first];
    assert_eq!(previews.len(), bookmarks.len());
    let Some(Preview::Ready(preview)) = previews.get(&reply("inbox/store", 0)) else { panic!("no preview of its reply") };
    assert!(preview.text.starts_with("Split it by responsibility"), "{}", preview.text);
}
