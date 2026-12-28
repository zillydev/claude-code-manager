use ccm_domain::SessionState;
use ccm_ui::list::automations::{Group, RunFilter};
use ccm_ui::state::automations::Page;
use rune::{Key, Mods};

use super::fixture::*;
use crate::support::{click, elements, focused, press, settle, type_text};

#[test]
fn the_overview_folds_quiet_runs_and_its_filter_unfolds_them() {
    let mut app = pinned().start();
    overview(&mut app, 1);
    let runs = |app: &crate::support::TestApp| elements(&app.rt).texts_under("runs").iter().filter(|t| t.contains("no-op")).count();
    assert_eq!(runs(&app), 1, "the newest of the streak stands for it");
    assert_eq!(elements(&app.rt).text_in("quiet:16", "quiet-says"), Some("14 quiet runs · 22 Nov – 05 Dec"));
    click(&mut app.rt, "quiet:16");
    settle(&mut app.rt);
    assert_eq!(runs(&app), 15);
    app.rt.update(|s, _| s.automations.filter = RunFilter::NotRun);
    settle(&mut app.rt);
    let listed = elements(&app.rt).texts_under("runs").join("|");
    assert!(listed.contains("missed") && !listed.contains("waiting"), "{listed}");
}

#[test]
fn a_run_opens_its_session_whole_and_the_way_back_is_the_run() {
    let mut app = asking().start();
    ask(&mut app);
    run_page(&mut app, 1, WAITING);
    let e = elements(&app.rt);
    let card = format!("run-session:{}", app.id(RESOLVE));
    assert_eq!(e.label_in(&card, "status"), Some("waiting for you"));
    assert!(e.text("run-session-asks").is_some_and(|says| says.starts_with('“')), "it says what it asks");
    click(&mut app.rt, "run-session-open");
    let id = app.sid(RESOLVE);
    app.until_shown(&id);
    settle(&mut app.rt);
    let e = elements(&app.rt);
    assert!(e.has("transcript") && e.has(ccm_ui::state::chat::DOCK), "its transcript and where it is answered");
    assert_eq!(e.text("crumb-run"), Some("Run #18"));
    assert_eq!(app.rt.state.automation_page(), None);
    click(&mut app.rt, "automation-back");
    settle(&mut app.rt);
    assert!(matches!(app.rt.state.automation_page(), Some(Page::Run { run, .. }) if *run == run_id(1, WAITING)));
    assert_eq!(app.rt.state.active_id(), None);
    // The card on the overview leads to the same session.
    overview(&mut app, 1);
    click(&mut app.rt, "need-answer");
    app.until_shown(&id);
    assert_eq!(app.rt.state.activity(&id).map(|a| a.state), Some(SessionState::AwaitingInput));
}

#[test]
fn the_output_follows_new_lines_and_ends_with_the_run() {
    let mut app = pinned().start();
    run_page(&mut app, 1, WAITING);
    let lines = |app: &crate::support::TestApp| app.rt.state.run_log().map_or(0, |log| log.lines);
    assert_eq!((lines(&app), elements(&app.rt).text("log-following")), (7, Some("following output")));
    let path = log_path(&app.config, 1, WAITING, 1);
    let day = crate::test_app::fixtures::iso(NOW)[..10].to_owned();
    let more: String = (0..200).map(|n| format!("{day}T09:12:00.000Z stdout line {n}\n")).collect();
    crate::test_app::append(&path, &format!("{more}{day}T09:12:01.000Z stdout half"));
    app.poll_until("the new lines", |rt| rt.state.run_log().is_some_and(|log| log.lines == 207));
    settle(&mut app.rt);
    let shown = |app: &crate::support::TestApp, says: &str| elements(&app.rt).texts_under("run-log").iter().any(|t| t.contains(says));
    assert!(shown(&app, "line 199") && !shown(&app, "half"), "at its end, with whole lines only");

    // Scrolled up, the reader stays where they are, and one press goes back to the end.
    let key = app.rt.state.run_log().unwrap().key();
    let (x, y) = app.rt.find(&key).unwrap();
    app.rt.pointer_move(x, y);
    app.rt.wheel(x, y, 2_000.0);
    settle(&mut app.rt);
    assert!(!shown(&app, "line 199"));
    click(&mut app.rt, "log-end");
    settle(&mut app.rt);
    assert!(shown(&app, "line 199"));

    // The attempt settles: what it wrote last comes, and no more is waited for.
    let file = app.config.path().join("automations/automations.json");
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    doc["automations"][automation(1)]["active"]["phase"] = "settling".into();
    std::fs::write(&file, doc.to_string()).unwrap();
    app.poll_until("the end", |rt| rt.state.run_log().is_some_and(|log| !log.live));
    assert_eq!(lines(&app), 208);
}

#[test]
fn the_sessions_popover_works_by_keys_and_lists_no_run_session() {
    let mut app = pinned().start();
    overview(&mut app, 1);
    assert_eq!(elements(&app.rt).text_in("automation-chats", "value"), Some("Sessions · 2"));
    click(&mut app.rt, "automation-chats");
    settle(&mut app.rt);
    assert_eq!(focused(&app.rt).as_deref(), Some("automation-sessions"));
    let listed = elements(&app.rt).texts_under("automation-sessions").join("|");
    assert!(listed.contains("Edit upstream sync script") && listed.contains("Initial setup"), "{listed}");
    assert!(!listed.contains("Resolve"), "a run's session is in its run: {listed}");
    press(&mut app.rt, Key::Down, Mods::default());
    press(&mut app.rt, Key::Enter, Mods::default());
    let id = app.sid("setup");
    app.until_shown(&id);
    settle(&mut app.rt);
    assert!(!app.rt.state.chats_open());
    assert_eq!(elements(&app.rt).text("crumb-run"), Some("Session"));
    click(&mut app.rt, "automation-back");
    settle(&mut app.rt);
    assert!(matches!(app.rt.state.automation_page(), Some(Page::Overview { automation: id }) if *id == automation(1)));
    click(&mut app.rt, "automation-chats");
    settle(&mut app.rt);
    crate::support::escape(&mut app.rt);
    settle(&mut app.rt);
    assert!(!app.rt.state.chats_open());
}

#[test]
fn a_new_session_starts_in_the_workspace_and_goes_back_to_the_overview() {
    let mut app = pinned().start();
    overview(&mut app, 1);
    click(&mut app.rt, "automation-chats");
    settle(&mut app.rt);
    click(&mut app.rt, "chats-new");
    app.pump_until("its start screen", |rt| rt.state.fresh_session().is_some());
    settle(&mut app.rt);
    assert!(app.rt.state.fresh_session().unwrap().ends_with(&automation(1)));
    type_text(&mut app.rt, "hello");
    click(&mut app.rt, "automation-back");
    settle(&mut app.rt);
    assert!(app.rt.state.automation_page().is_some());
}

#[test]
fn a_question_that_outlives_its_run_needs_the_user_until_it_is_answered() {
    let mut app = surviving().start();
    on_tab(&mut app);
    let row = format!("automation:{}", automation(1));
    let group = |app: &crate::support::TestApp| {
        let asks = app.rt.state.automation_asks();
        let listed = app.rt.state.listed_automations(&asks);
        listed.into_iter().find(|(_, all)| all.iter().any(|a| a.id == automation(1))).map(|(group, _)| group)
    };
    assert_eq!((group(&app), app.rt.state.automations_waiting()), (Some(Group::Active), 1));
    ask(&mut app);
    assert!(app.rt.state.automations()[0].active.is_none(), "its script is over");
    assert_eq!((group(&app), elements(&app.rt).text("automations-count")), (Some(Group::NeedsYou), Some("2")));
    assert_eq!(elements(&app.rt).text_in(&row, "says-text"), Some("waiting on your answer"));

    overview(&mut app, 1);
    assert_eq!(
        elements(&app.rt).text("need-title"),
        Some("Run #18 is waiting on your answer  ·  Resolve v7.1.2 merge conflict in src/space_manager.c")
    );
    click(&mut app.rt, "need-answer");
    let id = app.sid(RESOLVE);
    app.until_shown(&id);
    settle(&mut app.rt);
    assert_eq!(elements(&app.rt).text("crumb-run"), Some("Run #18"));
    crate::chat::past_dwell(&mut app);
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the answer", |rt| rt.state.automations_waiting() == 1);
    assert_eq!(group(&app), Some(Group::Active));
    click(&mut app.rt, "automation-back");
    settle(&mut app.rt);
    let page = Page::Run { automation: automation(1), run: run_id(1, WAITING), attempt: Some(1) };
    assert_eq!(app.rt.state.automation_page(), Some(&page));
}
