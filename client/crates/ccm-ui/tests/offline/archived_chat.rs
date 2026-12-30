//! A session of an archived workspace: its checkouts are gone, so the box says so and starts no turn there until the
//! workspace is back. The draft stays.

use ccm_domain::backend::chat::SendMode;
use ccm_ui::list::ProjectPick;
use rune::Key;

use crate::projects::{has, key, new_under, playing, project, went};
use crate::registry::{hold_repo, is_archived, pid, put_away, ready, registry_seed, start};
use crate::support::{Replay, TestApp, click, elements, reveal, settle, type_text};

fn open_with(app: &mut TestApp, pick: Option<ProjectPick>, session: &str) {
    ready(app);
    app.rt.update(|s, _| s.session_mut().set_project(pick));
    settle(&mut app.rt);
    let row = app.row(session);
    reveal(&mut app.rt, &row);
    click(&mut app.rt, &row);
    settle(&mut app.rt);
}

fn open(app: &mut TestApp, session: &str) {
    open_with(app, None, session);
}

/// Types `text` and presses Return, which sends nothing and leaves it in the box.
fn kept(app: &mut TestApp, text: &str) {
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, text);
    key(app, Key::Enter);
    app.quiet();
    assert_eq!(app.rt.state.session().chat.draft.text, text);
    assert!(!went(&app.rt, text));
}

#[test]
fn a_session_of_an_archived_workspace_starts_no_turn_until_it_is_unarchived() {
    let mut app = start(playing(registry_seed()));
    open_with(&mut app, Some(project("claims")), "session-15");
    assert!(has(&app, "workspace-archived"), "it says so before anything is typed");
    kept(&mut app, "Carry on");
    assert!(!app.rt.state.session().chat_button().enabled);

    click(&mut app.rt, "workspace-unarchive");
    app.pump_until("the workspace back", |rt| !elements(rt).has("workspace-archived"));
    assert!(!is_archived(&app, "claims"));
    click(&mut app.rt, "composer");
    key(&mut app, Key::Enter);
    app.pump_until("the prompt", |rt| went(rt, "Carry on"));
}

#[test]
fn a_workspace_archived_under_an_open_session_or_start_screen_takes_no_send() {
    let mut app = start(playing(registry_seed()));
    open(&mut app, "session-2");
    assert!(!has(&app, "workspace-archived"));
    put_away(&mut app, "selector");
    settle(&mut app.rt);
    assert!(has(&app, "workspace-archived"));
    kept(&mut app, "Carry on");

    let mut app = start(playing(registry_seed()));
    new_under(&mut app, project("uuid"));
    app.pump_until("its start screen", |rt| rt.state.session().fresh_session().is_some());
    put_away(&mut app, "uuid");
    settle(&mut app.rt);
    assert!(has(&app, "workspace-archived"));
    kept(&mut app, "Begin");
}

#[test]
fn a_turn_running_as_its_workspace_is_archived_takes_a_steer_and_a_stop_but_no_prompt_of_its_own() {
    let mut app = start(registry_seed().replay_any(Replay::new("claude-wire/turn-interrupt-text")));
    open(&mut app, "session-2");
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Explain it slowly.");
    key(&mut app, Key::Enter);
    app.until_host("session-2", ccm_domain::SessionState::Running);
    put_away(&mut app, "selector");
    settle(&mut app.rt);
    assert!(app.rt.state.session().chat_button().enabled, "Stop");
    type_text(&mut app.rt, "After that");
    assert!(app.rt.state.session().chat_button().enabled, "Steer");
    assert!(app.rt.state.session().chat_side_buttons(false).iter().all(|b| !b.enabled), "Queue and Interrupt");
    for mode in [SendMode::Queue, SendMode::Interrupt] {
        app.rt.update(move |s, _| assert!(s.session_mut().submit_as(mode, false).is_none()));
    }
    assert_eq!(app.rt.state.session().chat.draft.text, "After that");
    app.rt.update(|s, _| assert!(s.session_mut().submit_as(SendMode::Steer, false).is_some()));
}

#[test]
fn no_prompt_goes_to_a_workspace_while_it_is_being_archived() {
    let mut app = start(playing(registry_seed()));
    open(&mut app, "session-2");
    let held = hold_repo(&app, "cm");
    app.rt.update(|s, _| s.session_mut().archive_project(&pid("selector"), false));
    settle(&mut app.rt);
    assert_eq!(elements(&app.rt).texts_under("workspace-archived"), ["Archiving Selector Redesign…"]);
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Carry on");
    key(&mut app, Key::Enter);
    assert_eq!(app.rt.state.session().chat.draft.text, "Carry on");
    drop(held);
    app.pump_until("the archive", |rt| elements(rt).has("workspace-unarchive"));
    assert!(!went(&app.rt, "Carry on"));
}

#[test]
fn a_workspace_under_an_archived_repo_keeps_its_checkouts_and_its_sessions_go_on() {
    let mut app = start(playing(registry_seed()));
    open(&mut app, "session-2");
    put_away(&mut app, "cm");
    settle(&mut app.rt);
    assert!(!has(&app, "workspace-archived"));
    click(&mut app.rt, "composer");
    type_text(&mut app.rt, "Carry on");
    key(&mut app, Key::Enter);
    app.pump_until("the prompt", |rt| went(rt, "Carry on"));
}
