//! Regenerate title through Rune's real input, the hostless Claude played by `ccm-replay` from Claude Code 2.1.340's
//! recorded run (`claude-wire/regenerate-title`) and the signed-out answer derived from it (`{title: null}` beside an
//! account with no sign-in, as 2.1.340 answered on an empty config dir): the item under Rename, the title stored as
//! the alias with the session's file untouched, the still in-progress state on the row and the header with the item
//! disabled, a Rename that stands over a late answer, a failure line the menu's next opening reads away, and a running
//! session's host that never hears of it.

use std::time::Instant;

use ccm_domain::backend::meta::SessionMeta;
use ccm_domain::{Event, SessionState};
use ccm_ui::WindowShell;
use ccm_ui::state::catalog::Retitle;
use rune::{Key, Mods, Runtime};

use crate::support::{TALL, TestApp, busy, click, elements, inbox, press, right_click, type_text};
use crate::test_app::{NEVER, Replay, session_file};

/// What the recorded run answers, whatever it is asked.
const RECORDED: &str = "Rune client open snapshot wait";
const HOLD: &str = "title";

fn titled() -> Replay {
    Replay::new("claude-wire/regenerate-title")
}

/// `titled`, waiting before its answer until the test lets it go.
fn held(name: &str) -> Replay {
    titled().hold(name, "\"title\":\"Rune")
}

fn signed_out() -> Replay {
    Replay::new("claude-wire/regenerate-title-signed-out")
}

/// Takes Regenerate title from `row`'s menu, opened by a right-click on `on` (the row or the header).
fn regenerate(rt: &mut Runtime<WindowShell>, on: &str) {
    right_click(rt, on);
    click(rt, "action-regenerate-title");
}

fn meta_of(app: &TestApp, name: &str) -> SessionMeta {
    app.rt.state.session().data().meta.sessions.get(app.id(name)).cloned().unwrap_or_default()
}

/// How many title asks any hostless Claude read.
fn asks(app: &TestApp) -> usize {
    let log = app.config.path().join("cli").join("stdin-any-claude.log");
    std::fs::read_to_string(log).unwrap_or_default().matches("generate_session_title").count()
}

#[test]
fn regenerate_title_sits_under_rename_and_its_title_becomes_the_alias_with_the_file_untouched() {
    let mut app = inbox().replay_any(titled()).size(TALL).start();
    let (row, file) = (app.row("inbox/tokens"), session_file(&app.root, app.id("inbox/tokens")));
    let before = std::fs::read(&file).unwrap_or_default();
    assert_eq!(meta_of(&app, "inbox/tokens").alias.as_deref(), Some("Tokens"), "a manual rename to overwrite");
    right_click(&mut app.rt, &row);
    let tree = elements(&app.rt);
    let labels: Vec<&str> = ["action-rename", "action-regenerate-title", "action-tags", "action-note", "action-copy-link", "action-delete"]
        .iter()
        .map(|k| tree.texts_under(k).first().copied().unwrap_or_else(|| panic!("no {k}")))
        .collect();
    assert_eq!(labels, ["Rename", "Regenerate title", "Tags…", "Note…", "Copy link", "Delete…"]);
    click(&mut app.rt, "action-regenerate-title");
    app.pump_until("the new title", |rt| rt.state.session().data().meta.sessions.values().any(|m| m.alias.as_deref() == Some(RECORDED)));
    app.settle();
    let tree = elements(&app.rt);
    assert_eq!(tree.text_in(&row, "title"), Some(RECORDED));
    assert!(!tree.has("title-status"), "the status line is gone with the call");
    assert_eq!(asks(&app), 1);
    assert_eq!(std::fs::read(&file).unwrap_or_default(), before, "the session's file is untouched");

    right_click(&mut app.rt, &row);
    click(&mut app.rt, "action-rename");
    assert_eq!(app.rt.state.session().renaming.draft.text, RECORDED, "Rename opens holding the new title");
    press(&mut app.rt, Key::Backspace, Mods::default());
    press(&mut app.rt, Key::Enter, Mods::default());
    app.settle();
    assert_eq!(meta_of(&app, "inbox/tokens").alias, None);
    assert_eq!(elements(&app.rt).text_in(&row, "title"), Some(app.listed("inbox/tokens").title.as_str()), "the CLI's title returns");
}

#[test]
fn while_one_is_out_the_row_and_header_say_so_still_and_the_item_is_disabled() {
    let mut app = inbox().replay_any(held(HOLD)).size(TALL).start();
    let row = app.row("inbox/discovery");
    click(&mut app.rt, &row);
    let name = elements(&app.rt).text("session-name").map(str::to_owned);
    regenerate(&mut app.rt, "session-header");
    let tree = elements(&app.rt);
    assert_eq!(tree.text_in(&row, "title-status"), Some("Regenerating title…"), "in the frame that starts the call");
    assert_eq!(tree.text("session-title-status"), Some("Regenerating title…"), "the header too");
    assert!(!tree.has("session-prompt") && tree.text_in(&row, "prompt").is_none(), "in the prompt's place");
    assert_eq!(tree.text("session-name").map(str::to_owned), name, "the name stays until the answer");
    app.hold(HOLD);

    right_click(&mut app.rt, &row);
    assert_eq!(elements(&app.rt).texts_under("action-regenerate-title"), ["Regenerating title…"]);
    click(&mut app.rt, "action-regenerate-title");
    assert!(app.rt.state.session().row_menu().is_some(), "a disabled item takes no press");
    press(&mut app.rt, Key::Down, Mods::default());
    press(&mut app.rt, Key::Enter, Mods::default());
    assert!(app.rt.state.session().row_menu().is_some(), "nor Return");
    press(&mut app.rt, Key::Escape, Mods::default());
    assert_eq!(asks(&app), 1, "nothing new is asked");

    app.release(HOLD);
    app.pump_until("the new title", |rt| elements(rt).text("session-name") == Some(RECORDED));
    let tree = elements(&app.rt);
    assert!(!tree.has("session-title-status") && !tree.has("title-status"));
    assert_eq!(meta_of(&app, "inbox/discovery").note.as_deref().map(str::is_empty), Some(false), "the rest of its meta stays");
}

#[test]
fn a_rename_while_one_is_out_stands_over_the_late_answer() {
    const OTHER: &str = "other-title";
    let mut app = inbox().replay_hostless(held(HOLD).then(held(OTHER))).size(TALL).start();
    let (row, other) = (app.row("inbox/discovery"), app.row("inbox/dark"));
    let session = app.sid("inbox/discovery");
    regenerate(&mut app.rt, &row);
    app.hold(HOLD);
    let Some(&Retitle::Asking { ask, .. }) = app.rt.state.session().data().retitle(&session) else { panic!("no title request") };
    right_click(&mut app.rt, &row);
    click(&mut app.rt, "action-rename");
    type_text(&mut app.rt, "Mine");
    press(&mut app.rt, Key::Enter, Mods::default());
    assert!(!elements(&app.rt).has("title-status"), "the status line goes with the Return");

    // Let the independent request finish first so it cannot stand in for the renamed row's answer.
    regenerate(&mut app.rt, &other);
    app.hold(OTHER);
    app.release(OTHER);
    app.pump_until("the second title", |rt| elements(rt).text_in(&other, "title") == Some(RECORDED));

    app.release(HOLD);
    let late = Event::TitleRegenerated { session, ask, title: Ok(RECORDED.to_owned()) };
    let deadline = Instant::now() + NEVER;
    while !app.rt.state.shared().absorb_checking(Some(&late)) {
        assert!(app.wait(deadline), "no {late:?} within {NEVER:?}");
    }
    app.settle();
    assert_eq!(meta_of(&app, "inbox/discovery").alias.as_deref(), Some("Mine"), "the typed alias stands");
    assert_eq!(elements(&app.rt).text_in(&row, "title"), Some("Mine"));
}

#[test]
fn a_failure_says_why_until_the_menu_opens_again_and_the_name_stays() {
    let mut app = inbox().replay_any(signed_out()).size(TALL).start();
    let row = app.row("inbox/discovery");
    let name = elements(&app.rt).text_in(&row, "title").map(str::to_owned);
    regenerate(&mut app.rt, &row);
    let says = "Couldn't regenerate: Claude Code is signed out";
    let failed = |rt: &Runtime<WindowShell>| elements(rt).text_in(&row, "title-status") == Some(says);
    app.pump_until("the failure", failed);
    assert_eq!(asks(&app), 1);
    assert_eq!(elements(&app.rt).text_in(&row, "title").map(str::to_owned), name, "the name is unchanged");
    assert_eq!(meta_of(&app, "inbox/discovery").alias, None);
    app.settle();
    assert_eq!(elements(&app.rt).text_in(&row, "title-status"), Some(says), "it stays");

    right_click(&mut app.rt, &row);
    let tree = elements(&app.rt);
    assert!(!tree.has("title-status"), "the menu opening reads it away");
    assert_eq!(tree.texts_under("action-regenerate-title"), ["Regenerate title"], "and offers a retry");
    click(&mut app.rt, "action-regenerate-title");
    app.pump_until("the second failure", failed);
    assert_eq!(asks(&app), 2, "the retry asks again even if the reply lands in the click frame");
}

#[test]
fn a_running_sessions_host_never_hears_of_it_and_its_turn_runs_on() {
    let mut app = busy(inbox().replay_any(titled()).size(TALL), "inbox/login");
    let (row, id) = (app.row("inbox/login"), app.sid("inbox/login"));
    regenerate(&mut app.rt, &row);
    app.pump_until("the new title", |rt| {
        rt.state.session().data().meta.sessions.get(id.as_str()).and_then(|m| m.alias.as_deref()) == Some(RECORDED)
    });
    app.settle();
    assert_eq!(elements(&app.rt).label_in(&row, "status"), Some("running"), "the dot keeps showing the turn");
    assert_eq!(app.rt.state.session().activity(&id).map(|a| a.state), Some(SessionState::Running));
    // The host asks its own `persist: true` title of an untitled session as the turn starts; never this one.
    let host = app.wire("inbox/login");
    assert!(!host.contains("\"persist\":false"), "its host got no request: {host}");
    assert_eq!(asks(&app), 1, "a hostless Claude of its own did");
    app.release("end");
    app.pump_until("the turn's end", |rt| rt.state.session().activity(&id).is_none_or(|a| a.state != SessionState::Running));
}
