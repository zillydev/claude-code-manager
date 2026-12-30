//! A session keeps its appearance mode: picked from the header or ⌘⇧D, it is saved as that session's own in
//! `session-meta.json`, so other sessions stay on Settings' default, the session comes back in it after another one
//! showed, after a restart and in another window; Settings' default moves only the sessions without one of their own.

use ccm_core::persist::MetaStore;
use ccm_domain::backend::meta::MetaDoc;
use ccm_ui::WindowShell;
use ccm_ui::tokens::WINDOW;
use rune::Runtime;

use crate::support::{Seed, TALL, TestApp, click, cmd, cmd_shift, elements, frames, inbox, menu_item, settle, snap};

const A: &str = "inbox/login";
const B: &str = "inbox/dark";
const C: &str = "inbox/notes";

fn start(seed: Seed) -> TestApp {
    seed.size(TALL).start()
}

fn open(app: &mut TestApp, name: &str) {
    let (row, id) = (app.row(name), app.sid(name));
    click(&mut app.rt, &row);
    app.until_shown(&id);
    settle(&mut app.rt);
}

fn pick(rt: &mut Runtime<WindowShell>, name: &str) {
    click(rt, "header-mode");
    let item = menu_item(rt, name);
    click(rt, &item);
    settle(rt);
}

/// The mode the window shows, as the header's trigger names it.
fn shown(rt: &Runtime<WindowShell>) -> (&'static str, Option<String>) {
    (rt.state.session().mode().id, elements(rt).text_in("header-mode", "value").map(str::to_owned))
}

/// `session-meta.json` as stored, once the backend wrote `session`'s mode as `want`.
fn stored_once(app: &mut TestApp, session: &str, want: Option<&str>) -> MetaDoc {
    let (path, id) = (app.config.meta_json(), app.id(session).to_owned());
    let mode = |doc: &MetaDoc| doc.sessions.get(&id).and_then(|m| m.mode.clone());
    let read = move || MetaStore::new(&path).load().map(|s| s.doc).unwrap_or_default();
    let reader = read.clone();
    let want = want.map(str::to_owned);
    app.pump_until("the session's mode on disk", move |_| mode(&reader()) == want);
    read()
}

#[test]
fn a_mode_picked_for_one_session_leaves_the_others_on_the_default_and_comes_back_with_it() {
    let mut app = start(inbox());
    open(&mut app, A);
    assert_eq!(shown(&app.rt), ("default", Some("Default".into())));
    pick(&mut app.rt, "Conversation");
    assert_eq!(shown(&app.rt), ("conversation", Some("Conversation".into())));

    open(&mut app, B);
    assert_eq!(shown(&app.rt), ("default", Some("Default".into())), "B follows Settings' default");
    cmd_shift(&mut app.rt, 'd');
    settle(&mut app.rt);
    assert_eq!(shown(&app.rt).0, "conversation", "⌘⇧D steps B on its own");
    cmd_shift(&mut app.rt, 'd');
    settle(&mut app.rt);
    assert_eq!(shown(&app.rt).0, "inputs");
    snap(&mut app.rt, TALL, "session-mode-b-inputs");

    open(&mut app, A);
    assert_eq!(shown(&app.rt), ("conversation", Some("Conversation".into())), "A comes back in its own mode");
    let (_, mut window) = app.second_window(Some(app.sid(A)));
    let drawn = |rt: &Runtime<WindowShell>| rt.state.session().transcript_view().rows().len() > 1;
    app.pump_with(&mut [&mut window], "A's rows in a new window", |_, others| others.iter().all(|w| drawn(w)));
    settle(&mut window);
    assert_eq!(shown(&window), ("conversation", Some("Conversation".into())), "a new window opens A in its own mode");
    snap(&mut window, WINDOW, "session-mode-a-conversation");
    open(&mut app, C);
    assert_eq!(shown(&app.rt).0, "default", "a session never switched is untouched");
    open(&mut app, B);
    assert_eq!(shown(&app.rt).0, "inputs");

    let doc = stored_once(&mut app, B, Some("inputs"));
    assert_eq!(doc.sessions[app.id(A)].mode.as_deref(), Some("conversation"));
    assert!(doc.sessions.get(app.id(C)).is_none_or(|m| m.mode.is_none()), "C saved no mode");
    assert_eq!(doc.sessions[app.id(A)].tags, ["bug"], "the session's other meta is kept");
}

#[test]
fn a_sessions_mode_survives_a_restart() {
    let mut first = start(inbox());
    open(&mut first, A);
    pick(&mut first.rt, "Everything");
    let saved = stored_once(&mut first, A, Some("everything"));
    drop(first);

    let mut app = start(Seed::new().files(move |config, _| {
        MetaStore::new(config.meta_json()).save(&MetaDoc::default(), saved).unwrap_or_else(|e| panic!("{e}"));
    }));
    open(&mut app, A);
    assert_eq!(shown(&app.rt), ("everything", Some("Everything".into())), "A reopens in its saved mode");
    open(&mut app, B);
    assert_eq!(shown(&app.rt).0, "default");
}

#[test]
fn picking_the_default_mode_for_a_session_makes_it_follow_settings_again() {
    let mut app = start(Seed::new());
    open(&mut app, A);
    pick(&mut app.rt, "Inputs");
    stored_once(&mut app, A, Some("inputs"));
    pick(&mut app.rt, "Default");
    stored_once(&mut app, A, None);
    assert_eq!(shown(&app.rt).0, "default");
}

#[test]
fn the_settings_default_moves_only_the_sessions_without_a_mode_of_their_own() {
    let mut app = start(Seed::new());
    open(&mut app, A);
    pick(&mut app.rt, "Inputs");
    open(&mut app, B);

    cmd(&mut app.rt, ',');
    click(&mut app.rt, "settings-default-mode");
    let item = menu_item(&app.rt, "Conversation");
    click(&mut app.rt, &item);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().config().appearance.default_mode, "conversation");
    assert_eq!(app.rt.state.session().mode().id, "conversation", "the shown session, with no mode of its own, follows at once");
    cmd(&mut app.rt, ',');
    settle(&mut app.rt);

    open(&mut app, A);
    assert_eq!(shown(&app.rt).0, "inputs", "A keeps its own");
    open(&mut app, C);
    assert_eq!(shown(&app.rt).0, "conversation", "C follows the new default");
    let doc = stored_once(&mut app, A, Some("inputs"));
    assert!([B, C].iter().all(|s| doc.sessions.get(app.id(s)).is_none_or(|m| m.mode.is_none())), "B and C saved no mode");
}

#[test]
fn a_mode_picked_in_one_window_reaches_another_window_showing_that_session_only() {
    let mut app = start(Seed::new());
    open(&mut app, A);
    let (_, mut other) = app.second_window(Some(app.sid(A)));
    let (_, mut third) = app.second_window(Some(app.sid(B)));
    frames(&mut [&mut app.rt, &mut other, &mut third]);
    pick(&mut app.rt, "Truncated");
    frames(&mut [&mut app.rt, &mut other, &mut third]);
    assert_eq!(other.state.session().mode().id, "truncated", "the other window showing A follows");
    assert_eq!(third.state.session().mode().id, "default", "a window showing B does not");
    assert_eq!(elements(&other).text_in("header-mode", "value"), Some("Truncated"));
}

#[test]
fn two_picks_in_one_frame_land_as_the_last() {
    let mut app = start(Seed::new());
    open(&mut app, A);
    app.rt.update(|s, _| {
        let s = s.session_mut();
        s.set_mode("conversation");
        s.set_mode("default");
    });
    settle(&mut app.rt);
    assert_eq!(shown(&app.rt), ("default", Some("Default".into())));
    let doc = stored_once(&mut app, A, None);
    assert!(doc.sessions.get(app.id(A)).is_none_or(|m| m.mode.is_none()), "the second pick cleared the first's save");
    assert!(app.rt.state.session().data().meta.sessions.get(app.id(A)).is_none_or(|m| m.mode.is_none()), "and the window's copy agrees");
}
