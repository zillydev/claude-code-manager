use super::fixture::*;
use crate::header_zed::opened;
use crate::projects::act;
use crate::support::{click, cmd, elements, press, settle, type_text};
use rune::{Key, Mods};

fn rows(app: &crate::support::TestApp) -> Vec<(String, Vec<String>)> {
    let named = |id: &str| (1..=9).find(|k| automation(*k) == id).map(|k| k.to_string()).unwrap_or_default();
    let of = |(group, list): (ccm_ui::list::automations::Group, Vec<_>)| {
        let list: Vec<&ccm_domain::backend::automations::AutomationView> = list;
        (group.label().to_owned(), list.iter().map(|a| named(&a.id)).collect())
    };
    app.rt.state.session().listed_automations(&app.rt.state.session().automation_asks()).into_iter().map(of).collect()
}

#[test]
fn the_tab_groups_by_need_and_its_badge_counts_what_needs_the_user() {
    let mut app = pinned().start();
    on_tab(&mut app);
    let shown = rows(&app);
    let group = |name: &str| shown.iter().find(|(g, _)| g == name).map(|(_, rows)| rows.join(",")).unwrap_or_default();
    assert_eq!((group("NEEDS YOU"), group("ACTIVE"), group("PAUSED")), ("1,2".to_owned(), "4,3".to_owned(), "5".to_owned()));
    let e = elements(&app.rt);
    assert_eq!(e.text("automations-total"), Some("5 automations · next: MacBook backup 11:00"));
    assert_eq!(e.text_in("tab-automations", "automations-count"), Some("2"));
    let says = |key: u8, child: &str| e.text_in(&format!("automation:{}", automation(key)), child).map(str::to_owned);
    assert_eq!(says(1, "says-text").as_deref(), Some("waiting on your answer (v7.1.2 merge conflict)"));
    assert_eq!(says(1, "schedule").as_deref(), Some("daily 09:00 · next 23h"));
    assert_eq!(says(2, "says-text").as_deref(), Some("git fetch failed (exit 128)"));
    assert_eq!(says(2, "schedule").as_deref(), Some("daily 09:00 · retrying in 18m"));
    assert_eq!((says(2, "place").as_deref(), says(3, "place").as_deref()), (Some("sketchybar"), Some("Personal")));
    assert_eq!(says(5, "schedule").as_deref(), Some("Sun 10:00"), "a paused one comes next at no time");
}

#[test]
fn the_name_box_and_the_work_filter_are_the_tabs_own() {
    let mut app = pinned().start();
    on_tab(&mut app);
    click(&mut app.rt, "automation-filter");
    type_text(&mut app.rt, "sketchy");
    settle(&mut app.rt);
    assert_eq!(rows(&app), [("NEEDS YOU".to_owned(), vec!["2".to_owned()])], "by the repo it is under");
    assert!(app.rt.state.session().filters.text.text.is_empty());
    click(&mut app.rt, "automation-filter-clear");
    click(&mut app.rt, "filter-project");
    settle(&mut app.rt);
    let e = elements(&app.rt);
    let listed = e.texts_under("menu").join("|");
    assert!(listed.contains("All spaces") && listed.contains("5 automations") && listed.contains("yabai"), "{listed}");
    assert!(!listed.contains("Rune Virtualizer"), "a workspace that is no automation is not offered: {listed}");
    let pick = ccm_ui::list::ProjectPick::Space("acme".into());
    app.rt.update(move |s, _| {
        let s = s.session_mut();
        s.close_menu();
        s.set_project(Some(pick));
    });
    settle(&mut app.rt);
    assert_eq!(rows(&app), []);
    assert_eq!(elements(&app.rt).text("automations-empty"), Some("No automation matches."));
    assert_eq!(app.rt.state.session().filters.project, None, "the Sessions tab keeps its own");
}

#[test]
fn a_repo_opens_in_zed_from_the_tabs_work_filter() {
    let mut app = pinned().start();
    on_tab(&mut app);
    cmd(&mut app.rt, 'p');
    settle(&mut app.rt);
    let there = app.rt.state.session().data().projects.repos.iter().find(|r| r.name == "yabai").map(|r| r.path.clone()).unwrap();
    std::fs::create_dir_all(&there).unwrap();
    act(&mut app, "yabai");
    click(&mut app.rt, "project-zed");
    opened(&mut app, there.as_ref(), 1);
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().open_menu_kind(), None);
    assert!(app.rt.state.session().on_automations() && !elements(&app.rt).has("menu"));
    assert_eq!(app.rt.state.session().automations.project, None, "it picks nothing");
}

#[test]
fn new_searches_spaces_and_repos_once_and_makes_nothing_before_the_first_send() {
    let mut app = pinned().start();
    on_tab(&mut app);
    let before = crate::registry::all_stored(&app);
    click(&mut app.rt, "new-automation");
    type_text(&mut app.rt, "yab");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().menu_items(ccm_ui::state::Menu::NewAutomation).len(), 1, "one search over both");
    press(&mut app.rt, Key::Enter, Mods::default());
    settle(&mut app.rt);
    let target = app.rt.state.session().chat.lazy.as_ref().map(|l| l.target.clone()).unwrap();
    assert!(target.automation && target.repo.is_some());
    assert!(target.key().starts_with("lazy:automation/personal:"), "{}", target.key());
    assert!(elements(&app.rt).texts_under("start-title").join(" ").contains("New automation in yabai"));
    assert!(!elements(&app.rt).has("start-place"), "the title's menu moves work, which an automation is not");
    assert_eq!(crate::registry::all_stored(&app), before);

    let pick = ccm_ui::list::ProjectPick::Space("personal".into());
    app.rt.update(move |s, _| s.session_mut().set_project(Some(pick)));
    click(&mut app.rt, "new-automation");
    settle(&mut app.rt);
    assert_eq!(app.rt.state.session().open_menu_kind(), None, "a filtered space needs no search");
    let target = app.rt.state.session().chat.lazy.as_ref().map(|l| l.target.clone()).unwrap();
    assert_eq!((target.space.as_str(), target.repo, target.automation), ("personal", None, true));

    type_text(&mut app.rt, "Check the feeds every morning");
    press(&mut app.rt, Key::Enter, Mods::default());
    let known: Vec<String> = app.rt.state.session().automations().iter().map(|a| a.id.clone()).collect();
    app.pump_until("the new draft", |rt| rt.state.session().automations().iter().any(|a| !known.contains(&a.id)));
    let made = app.rt.state.session().automations().iter().find(|a| !known.contains(&a.id)).map(|a| (a.enabled, a.applied.is_some()));
    assert_eq!(made, Some((false, false)), "a draft, off until it is set up");
}
