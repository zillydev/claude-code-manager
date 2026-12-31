use ccm_core::Command;
use ccm_domain::SessionState;
use ccm_domain::backend::AutomationsCommand;
use ccm_domain::backend::automations::RunsWanted;
use ccm_ui::list::automations::{Group, RunFilter};
use ccm_ui::state::automations::Page;
use rune::{Key, Mods};

use super::fixture::*;
use crate::support::{click, elements, press, settle};

#[test]
fn the_overview_folds_quiet_runs_and_its_filter_unfolds_them() {
    let mut app = pinned().start();
    overview(&mut app, 1);
    let runs = |app: &crate::support::TestApp| elements(&app.rt).texts_under("runs").iter().filter(|t| t.contains("no-op")).count();
    assert_eq!(runs(&app), 1, "the newest of the streak stands for it");
    assert_eq!(elements(&app.rt).text_in("quiet:16", "fold-says"), Some("14 quiet runs · 22 Nov – 05 Dec"));
    click(&mut app.rt, "quiet:16");
    settle(&mut app.rt);
    assert_eq!(runs(&app), 15);
    app.rt.update(|s, _| s.session_mut().automations.filter = RunFilter::NotRun);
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
    assert_eq!(app.rt.state.session().automation_page(), None);
    click(&mut app.rt, "automation-back");
    settle(&mut app.rt);
    assert!(matches!(app.rt.state.session().automation_page(), Some(Page::Run { run, .. }) if *run == run_id(1, WAITING)));
    assert_eq!(app.rt.state.session().active_id(), None);
    // The card on the overview leads to the same session.
    overview(&mut app, 1);
    click(&mut app.rt, "need-answer");
    app.until_shown(&id);
    assert_eq!(app.rt.state.session().activity(&id).map(|a| a.state), Some(SessionState::AwaitingInput));
}

#[test]
fn the_output_follows_new_lines_and_ends_with_the_run() {
    let mut app = pinned().start();
    run_page(&mut app, 1, WAITING);
    let lines = |app: &crate::support::TestApp| app.rt.state.session().run_log().map_or(0, |log| log.lines);
    assert_eq!((lines(&app), elements(&app.rt).text("log-following")), (7, Some("following output")));
    let path = log_path(&app.config, 1, WAITING, 1);
    let day = crate::test_app::fixtures::iso(NOW)[..10].to_owned();
    let more: String = (0..200).map(|n| format!("{day}T09:12:00.000Z stdout line {n}\n")).collect();
    crate::test_app::append(&path, &format!("{more}{day}T09:12:01.000Z stdout half"));
    app.poll_until("the new lines", |rt| rt.state.session().run_log().is_some_and(|log| log.lines == 207));
    settle(&mut app.rt);
    let shown = |app: &crate::support::TestApp, says: &str| elements(&app.rt).texts_under("run-log").iter().any(|t| t.contains(says));
    assert!(shown(&app, "line 199") && !shown(&app, "half"), "at its end, with whole lines only");

    // Scrolled up, the reader stays where they are, and one press goes back to the end.
    let key = app.rt.state.session().run_log().unwrap().key();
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
    app.poll_until("the end", |rt| rt.state.session().run_log().is_some_and(|log| !log.live));
    assert_eq!(lines(&app), 208);
}

#[test]
fn a_run_that_cannot_be_read_says_why_until_a_retry_reads_it() {
    let mut app = long().on_fleet().start();
    let held = unread(&mut app);
    let path = home(&app.config, 1).join("runs.jsonl");
    let fleet = std::sync::Arc::clone(app.fleet.as_ref().unwrap());
    let asked = || {
        let one = |c: &Command| matches!(c, Command::Automations(AutomationsCommand::Runs { wanted: RunsWanted::One { .. }, .. }));
        fleet.sent_to("This Mac").iter().filter(|c| one(c)).count()
    };
    let e = elements(&app.rt);
    assert!(e.text("run-why").is_some_and(|why| why.contains("runs.jsonl line 1")), "{:?}", e.text("run-why"));
    assert!(!e.has("run-reading"));
    settle(&mut app.rt);
    assert_eq!(asked(), 1, "nothing asks again by itself");

    // Still broken, a retry says so again; so does coming back to the page.
    click(&mut app.rt, "run-retry");
    app.pump_until("the second failure", |rt| elements(rt).has("run-failed"));
    assert_eq!(asked(), 2);
    app.rt.update(|s, _| {
        s.session_mut().open_automation(&automation(1));
        s.session_mut().open_run(&automation(1), &run_id(1, OLD));
    });
    app.pump_until("the third failure", |rt| elements(rt).has("run-failed"));
    assert_eq!(asked(), 3);
    assert_eq!(app.rt.state.session().data().runs_of(&automation(1)).unwrap().error, None, "the list it left is still good");

    std::fs::write(&path, &held).unwrap();
    click(&mut app.rt, "run-retry");
    app.pump_until("the run", |rt| rt.state.session().shown_run().is_some());
    settle(&mut app.rt);
    let e = elements(&app.rt);
    assert_eq!((e.text("run-number"), e.has("run-failed")), (Some("Run #5"), false));

    // The automations themselves can fail to read under an open page.
    let path = app.config.path().join("automations/automations.json");
    let held = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, "half a record").unwrap();
    app.poll_until("the unreadable automations", |rt| elements(rt).has("run-failed"));
    std::fs::write(&path, &held).unwrap();
    click(&mut app.rt, "run-retry");
    app.pump_until("the run again", |rt| rt.state.session().shown_run().is_some());
}

#[test]
fn an_automation_whose_history_cannot_be_read_says_so_and_leaves_the_others_as_they_were() {
    let mut app = pinned().start();
    overview(&mut app, 1);
    let path = home(&app.config, 1).join("runs.jsonl");
    let held = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, "half a row\n").unwrap();
    app.poll_until("its card", |rt| elements(rt).has("need-history"));
    let e = elements(&app.rt);
    assert!(e.text_in("need-history", "need-under").is_some_and(|why| why.contains("runs.jsonl line 1")));
    assert!(!e.has("automations-error"), "the tab itself is fine");

    let other = automation(2);
    let latest =
        |app: &crate::support::TestApp| app.rt.state.session().data().automations.get(&other)?.latest.as_ref().map(|r| r.id.clone());
    let last = latest(&app).expect("another's history is still read");
    app.rt.update(|s, _| s.session_mut().open_run(&other, &last));
    app.pump_until("another's run", |rt| rt.state.session().shown_run().is_some_and(|(run, _)| run.id == last));
    settle(&mut app.rt);
    assert!(!elements(&app.rt).has("run-failed"));

    overview(&mut app, 1);
    std::fs::write(&path, &held).unwrap();
    app.poll_until("its runs read again", |rt| {
        let runs = rt.state.session().data().runs_of(&automation(1));
        !elements(rt).has("need-history") && runs.is_some_and(|r| r.error.is_none())
    });
}

#[test]
fn a_question_that_outlives_its_run_needs_the_user_until_it_is_answered() {
    let mut app = surviving().start();
    on_tab(&mut app);
    let row = format!("automation:{}", automation(1));
    let group = |app: &crate::support::TestApp| {
        let asks = app.rt.state.session().automation_asks();
        let listed = app.rt.state.session().listed_automations(&asks);
        listed.into_iter().find(|(_, all)| all.iter().any(|a| a.id == automation(1))).map(|(group, _)| group)
    };
    assert_eq!((group(&app), app.rt.state.session().automations_waiting()), (Some(Group::Active), 1));
    ask(&mut app);
    assert!(app.rt.state.session().automations()[0].active.is_none(), "its script is over");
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
    app.pump_until("the answer", |rt| rt.state.session().automations_waiting() == 1);
    assert_eq!(group(&app), Some(Group::Active));
    click(&mut app.rt, "automation-back");
    settle(&mut app.rt);
    let page = Page::Run { automation: automation(1), run: run_id(1, WAITING), attempt: Some(1) };
    assert_eq!(app.rt.state.session().automation_page(), Some(&page));
}
