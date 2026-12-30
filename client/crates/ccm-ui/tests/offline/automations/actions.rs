use ccm_domain::backend::automations::{AutomationAction, AutomationOutcome, AutomationsCommand, RunStatus, RunView};
use ccm_domain::backend::projects::ProjectsCommand;
use ccm_domain::backend::wire::PROJECTS;
use ccm_domain::{Command, Event};
use ccm_ui::state::automations::Page;
use serde_json::Value;

use super::fixture::*;
use crate::support::{Seed, TestApp, click, elements, menu_item, settle};

/// Job `key`'s record in `automations.json`.
fn record(app: &TestApp, key: u8) -> Value {
    let text = std::fs::read_to_string(app.config.path().join("automations/automations.json")).unwrap();
    serde_json::from_str::<Value>(&text).unwrap()["automations"][automation(key)].clone()
}

fn unresolved(app: &TestApp, key: u8) -> usize {
    app.rt.state.session().data().automations.get(&automation(key)).unwrap().unresolved.len()
}

/// An automation with a failure and a finding nobody opened, behind a quiet run.
fn findings() -> Seed {
    let day = |n: i64| NOW - n * DAY;
    let history = vec![
        ran(1, day(3), "failed", "disk full").because("exit 1"),
        ran(2, day(2), "attention", "two photos are damaged"),
        ran(3, day(1), "quiet", "all copied"),
    ];
    seed(vec![Job { history, unresolved: vec![1, 2], ..job(1, "Photo export") }], &[])
}

#[test]
fn opening_a_run_settles_its_own_finding_and_no_other() {
    let mut app = findings().start();
    overview(&mut app, 1);
    assert_eq!(unresolved(&app, 1), 2, "the overview opens none");
    click(&mut app.rt, &format!("run:{}", run_id(1, 3)));
    settle(&mut app.rt);
    assert_eq!(unresolved(&app, 1), 2, "a quiet run holds none");
    click(&mut app.rt, "automation-back");
    settle(&mut app.rt);
    click(&mut app.rt, &format!("run:{}", run_id(1, 2)));
    app.pump_until("the finding settled", |rt| rt.state.session().data().automations.get(&automation(1)).unwrap().unresolved.len() == 1);
    assert_eq!(record(&app, 1)["unresolved"][0]["run_id"], run_id(1, 1));
    assert_eq!(app.rt.state.session().automations_waiting(), 1);
    click(&mut app.rt, "automation-back");
    settle(&mut app.rt);
    click(&mut app.rt, "need-run");
    app.pump_until("nothing left", |rt| rt.state.session().automations_waiting() == 0);
}

#[test]
fn pause_is_stored_and_a_scheduler_that_is_not_there_says_so() {
    let mut app = pinned().start();
    overview(&mut app, 3);
    assert_eq!(elements(&app.rt).text_in("automation-turn", "value"), Some("Pause"));
    click(&mut app.rt, "automation-turn");
    app.pump_until("it paused", |rt| !rt.state.session().data().automations.get(&automation(3)).unwrap().enabled);
    assert_eq!(record(&app, 3)["enabled"], false);
    settle(&mut app.rt);
    assert_eq!(elements(&app.rt).text_in("automation-turn", "value"), Some("Resume"));
    click(&mut app.rt, "automation-run");
    app.pump_until("the refusal", |rt| rt.state.session().project_report().is_some_and(|r| r.failed));
    let says = app.rt.state.session().project_report().unwrap().text;
    assert!(says.starts_with("AmiAmi Rem 1/7 did not start.") && says.contains("ccm daemon install"), "{says}");
    assert!(!app.rt.state.session().automation_busy(&automation(3)));
}

#[test]
fn pause_and_archive_puts_an_enabled_automation_away_and_its_page_goes() {
    let mut app = pinned().start();
    overview(&mut app, 3);
    click(&mut app.rt, "automation-more");
    settle(&mut app.rt);
    let archive = menu_item(&app.rt, "Pause & archive");
    click(&mut app.rt, &archive);
    app.pump_until("it is put away", |rt| rt.state.session().data().automations.get(&automation(3)).is_none());
    app.pump_until("the word on it", |rt| rt.state.session().project_report().is_some());
    assert_eq!(app.rt.state.session().automation_page(), None);
    assert!(app.rt.state.session().project_report().unwrap().text.contains("paused and archived"));
    assert!(!crate::registry::all_stored(&app)["workspaces"][automation(3)]["archived_at"].is_null());
    assert_eq!(record(&app, 3)["enabled"], false);
}

#[test]
fn an_automation_is_linked_to_a_repo_and_never_to_the_knowledge_base() {
    let mut app = pinned().start();
    overview(&mut app, 3);
    click(&mut app.rt, "automation-more");
    settle(&mut app.rt);
    let link = menu_item(&app.rt, "Link to repo");
    click(&mut app.rt, &link);
    settle(&mut app.rt);
    let offered: Vec<String> =
        app.rt.state.session().menu_items(ccm_ui::state::Menu::AutomationRepo).into_iter().map(|i| i.label).collect();
    assert!(offered.contains(&"workbench".to_owned()) && !offered.contains(&"kb".to_owned()), "{offered:?}");
    let to = menu_item(&app.rt, "workbench");
    click(&mut app.rt, &to);
    app.pump_until("the link", |rt| rt.state.session().automation_name(&automation(3)).place == "workbench");
    assert_eq!(elements(&app.rt).text("automation-place"), Some("workbench"));
}

fn sent(app: &TestApp) -> Vec<Command> {
    app.fleet.as_ref().unwrap().sent_to("This Mac")
}

#[test]
fn a_daemon_that_knows_no_automations_is_never_asked_for_one() {
    let mut app = pinned().on_fleet().start();
    on_tab(&mut app);
    let fleet = app.fleet.clone().unwrap();
    fleet.local_offers(&[PROJECTS]);
    app.pump_until("the older daemon", |rt| !rt.state.session().data().works_automations());
    settle(&mut app.rt);
    assert!(app.rt.state.session().automations().is_empty(), "what the newer one said no longer holds");
    let e = elements(&app.rt);
    assert!(e.text("automations-empty").is_some_and(|says| says.contains("older than this app")));
    assert!(!e.has("new-automation"));
    let before = sent(&app).len();
    let id = automation(3);
    app.rt.update(move |s, _| {
        let s = s.session_mut();
        s.enable_automation(&id, false);
        s.archive_project(&id, true);
    });
    settle(&mut app.rt);
    assert!(!app.rt.state.session().automation_busy(&automation(3)), "no answer is to come");
    for command in &sent(&app)[before..] {
        let automates = matches!(command, Command::Automations(_))
            || matches!(command, Command::Projects(ProjectsCommand::Act { action, .. }) if action.needs_automations());
        assert!(!automates, "sent {command:?}");
    }
}

#[test]
fn an_automation_enabled_since_it_was_drawn_is_not_archived_unpaused() {
    let mut app = pinned().start();
    on_tab(&mut app);
    click(&mut app.rt, "filter-project");
    settle(&mut app.rt);
    // Enabled from a chat, before this window hears of it.
    let path = app.config.path().join("automations/automations.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    doc["automations"][automation(5)]["enabled"] = true.into();
    std::fs::write(&path, doc.to_string()).unwrap();
    app.rt.update(|s, _| s.session_mut().archive_project(&automation(5), false));
    app.pump_until("the refusal", |rt| rt.state.session().inline_on(&automation(5)).is_some());
    settle(&mut app.rt);
    let refused = elements(&app.rt).text("blocked-title").map(str::to_owned);
    assert_eq!(refused.as_deref(), Some("Not archived — the automation is enabled"));
    assert!(record(&app, 5)["enabled"].as_bool().unwrap());
    click(&mut app.rt, "project-force");
    app.pump_until("it is put away", |rt| rt.state.session().data().automations.get(&automation(5)).is_none());
    assert_eq!(record(&app, 5)["enabled"], false);
}

/// What the scheduler was asked, in order.
fn asked(app: &TestApp) -> Vec<(u64, AutomationAction)> {
    let act = |c| if let Command::Automations(AutomationsCommand::Act { ask, action }) = c { Some((ask, action)) } else { None };
    sent(app).into_iter().filter_map(act).collect()
}

#[test]
fn a_run_under_way_can_be_replaced_where_the_policy_cancels_it() {
    let help = |app: &TestApp, key: &str| elements(&app.rt).label(key).unwrap().to_owned();
    let run = |slot| AutomationAction::Run { automation: automation(1), slot };
    let mut app = pinned().on_fleet().start();
    overview(&mut app, 1);
    assert_eq!(help(&app, "automation-run"), "A run is under way");
    click(&mut app.rt, "automation-run");
    assert_eq!(asked(&app), [], "its policy skips a run while one goes");

    let mut app = replacing().on_fleet().start();
    let fleet = app.fleet.clone().unwrap();
    fleet.hold_automation_acts();
    overview(&mut app, 1);
    assert_eq!(help(&app, "automation-run"), "Cancel the run under way, then run it once");
    click(&mut app.rt, "automation-run");
    let (ask, action) = asked(&app).pop().unwrap();
    assert_eq!(action, run(None));
    fleet.push_local(Event::AutomationAction { ask, outcome: AutomationOutcome::Started { run: run_id(1, 19) } });
    app.pump_until("the answer", |rt| !rt.state.session().automation_busy(&automation(1)));
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().automation_page(), Some(&Page::Overview { automation: automation(1) }), "Run now stays here");

    // Re-run's page gives way to the new run, though only once the old one has ended.
    run_page(&mut app, 1, WAITING);
    assert_eq!(help(&app, "run-again"), "Cancel the run under way, then run this slot once more");
    click(&mut app.rt, "run-again");
    let (ask, action) = asked(&app).pop().unwrap();
    assert_eq!(action, run(None));
    let mut doc = (*app.rt.state.session().data().automations).clone();
    let at = doc.automations.iter().position(|a| a.id == automation(1)).unwrap();
    doc.automations[at].active.as_mut().unwrap().status = RunStatus::Canceling;
    fleet.push_local(Event::Automations(doc.clone()));
    fleet.push_local(Event::AutomationAction { ask, outcome: AutomationOutcome::Started { run: run_id(1, 20) } });
    app.pump_until("the answer", |rt| !rt.state.session().automation_busy(&automation(1)));
    settle(&mut app.rt);
    let shown = |app: &TestApp| app.rt.state.session().shown_run().map(|(run, _)| (run.number, run.status));
    assert_eq!(shown(&app), Some((WAITING, RunStatus::Canceling)), "the page still says what is ending");
    let before = asked(&app).len();
    click(&mut app.rt, "run-again");
    assert_eq!(asked(&app).len(), before, "nothing more starts while it ends");
    let next = RunView { id: run_id(1, 20), number: 20, status: RunStatus::Running, ..RunView::default() };
    doc.automations[at].active = Some(next);
    fleet.push_local(Event::Automations(doc));
    app.pump_until("the new run", |rt| rt.state.session().shown_run().is_some_and(|(run, _)| run.number == 20));
}

/// `pinned`, its waiting automation's policy canceling a run for the next.
fn replacing() -> Seed {
    let policy = "command = [\"python3\", \"run.py\"]\n[policy]\noverlap = \"cancel_previous\"\n";
    let jobs = vec![Job { toml: policy, ..sync() }];
    seed(jobs, &CHATS).files(|config, _| crate::registry::write(&log_path(config, 1, WAITING, 1), &output()))
}
