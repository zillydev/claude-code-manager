//! The project selector through its real controls: type-to-filter (a name, or a folder once the query holds `/`),
//! ↑/↓/Return, names by name with each folder as the row's tooltip, folders under a header only where a name collides,
//! the pick pinned on top over a rule, a long list scrolling inside its `max-h-64` cap, the default from Settings, and
//! Open in Zed beside it.

use std::collections::BTreeSet;

use ccm_ui::list::ProjectPick;
use ccm_ui::state::MenuItem;
use ccm_ui::state::menus::item_key;
use rune::{Key, Mods};

use crate::session_filters::{labels, pick_provider, tall};
use crate::support::{TALL, TestApp, click, elements, escape, inbox, menu_item, press, rect, settle, type_text};
use crate::test_app::relocate;

fn items(rt: &rune::Runtime<ccm_ui::State>) -> Vec<MenuItem> {
    let Some(menu) = rt.state.open_menu_kind() else { panic!("no menu") };
    rt.state.menu_items(menu)
}

/// "All folders", then each listed project's name once, by name.
fn names(app: &TestApp) -> Vec<String> {
    let projects: BTreeSet<String> = app.rt.state.rows().iter().map(|r| r.project.clone()).collect();
    std::iter::once("All folders".to_owned()).chain(projects).collect()
}

/// The folder `name` under the layout's `work/`.
fn work(app: &TestApp, name: &str) -> String {
    app.root.join("work").join(name).display().to_string()
}

/// `inbox` with core's store session moved to `<root>/srv/core`, so two folders share the name.
fn srv_core() -> TestApp {
    tall(inbox().copy(|root, ids| relocate(root, &ids["inbox/store"], &root.join("srv/core"))))
}

#[test]
fn the_project_selector_filters_as_you_type_and_works_from_the_keyboard() {
    let mut app = tall(inbox());
    let (want, all) = (names(&app), app.rt.state.rows().len());
    let rt = &mut app.rt;
    click(rt, "filter-project");
    assert_eq!(labels(rt), want, "one entry a name, by name");
    type_text(rt, "DOC");
    assert_eq!(labels(rt), ["docs-site"]);
    press(rt, Key::Enter, Mods::default());
    assert_eq!(rt.state.open_menu_kind(), None);
    assert_eq!(rt.state.filters.project, Some(ProjectPick::Name("docs-site".into())));
    assert!(rt.state.visible().all(|r| r.project == "docs-site"));
    assert_eq!(elements(rt).text("project-label"), Some("docs-site"));
    click(rt, "filter-project");
    assert_eq!(labels(rt)[..2], ["docs-site".to_owned(), "All folders".to_owned()], "the pick pinned on top");
    press(rt, Key::Down, Mods::default());
    press(rt, Key::Enter, Mods::default());
    assert_eq!(rt.state.filters.project, None);
    assert_eq!(rt.state.visible_len(), all);
}

#[test]
fn a_project_name_two_folders_share_splits_into_its_folders_under_its_name() {
    let mut app = srv_core();
    let (core, srv) = (work(&app, "core"), app.root.join("srv/core").display().to_string());
    let rt = &mut app.rt;
    click(rt, "filter-project");
    let at = labels(rt).iter().position(|l| *l == srv).unwrap_or_else(|| panic!("no {srv} in {:?}", labels(rt)));
    assert_eq!(labels(rt)[at..at + 2], [srv.clone(), core.clone()], "core's two folders, side by side, by path");
    assert_eq!(elements(rt).text_in(&format!("menu-section-{at}"), "section-name"), Some("CORE"), "a header over the name's folders");
    assert!(elements(rt).has(&format!("menu-rule-{}", at + 2)), "a rule closes the section before the next name");
    assert!(items(rt).iter().all(|i| i.detail.is_none()), "no path beside any name");
    type_text(rt, "/srv");
    assert_eq!(labels(rt), std::slice::from_ref(&srv), "a query holding / searches folders");
    for _ in 0.."/srv".len() {
        press(rt, Key::Backspace, Mods::default());
    }
    type_text(rt, "srv");
    assert_eq!(labels(rt), Vec::<String>::new(), "a plain word matches names only");
    for _ in 0.."srv".len() {
        press(rt, Key::Backspace, Mods::default());
    }
    let item = menu_item(rt, &srv);
    click(rt, &item);
    assert_eq!(rt.state.filters.project, Some(ProjectPick::Dir(ccm_ui::list::projects::Folder::local(srv.clone()))));
    assert_eq!(elements(rt).text("project-label").map(str::to_owned), Some(format!("core · {srv}")));
}

#[test]
fn a_project_with_one_folder_lists_its_name_alone_with_the_folder_as_its_tooltip() {
    let mut app = tall(inbox());
    let core = work(&app, "core");
    let rt = &mut app.rt;
    click(rt, "filter-project");
    assert!(items(rt).iter().all(|i| i.detail.is_none()));
    let at = labels(rt).iter().position(|l| l == "core").unwrap_or_else(|| panic!("no core"));
    let help = |key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.help);
    assert_eq!(help(&item_key(at)), Some(core), "core's folder");
    assert_eq!(help("menu-item-0"), None, "All folders names no folder");
}

#[test]
fn the_pick_pinned_on_top_is_ruled_off_from_the_rest() {
    let mut app = tall(inbox());
    let rt = &mut app.rt;
    click(rt, "filter-project");
    let docs = menu_item(rt, "docs-site");
    click(rt, &docs);
    click(rt, "filter-project");
    assert_eq!(labels(rt)[..2], ["docs-site".to_owned(), "All folders".to_owned()]);
    assert!(items(rt)[1].divider);
    let (top, rule, next) = (rect(rt, "menu-item-0"), rect(rt, "menu-rule-1"), rect(rt, "menu-item-1"));
    assert!(top[1] + top[3] <= rule[1] && rule[1] + rule[3] <= next[1], "the rule between them: {top:?} {rule:?} {next:?}");

    let mut app = srv_core();
    let (core, srv) = (work(&app, "core"), app.root.join("srv/core").display().to_string());
    let rt = &mut app.rt;
    click(rt, "filter-project");
    let item = menu_item(rt, &srv);
    click(rt, &item);
    click(rt, "filter-project");
    assert_eq!(labels(rt)[..2], [srv.clone(), "All folders".to_owned()]);
    assert_eq!(items(rt)[0].section, None, "the pinned folder leaves its section");
    assert!(elements(rt).has("menu-rule-1"));
    let at = labels(rt).iter().position(|l| *l == core).unwrap_or_else(|| panic!("no {core}"));
    assert_eq!(elements(rt).text_in(&format!("menu-section-{at}"), "section-name"), Some("CORE"), "which still heads the other folder");
}

#[test]
fn a_long_project_list_scrolls_inside_its_capped_list() {
    let mut app = srv_core();
    let rt = &mut app.rt;
    click(rt, "filter-project");
    let count = items(rt).len();
    assert!(count >= 9, "more projects than the list shows at once: {:?}", labels(rt));
    let cap = ccm_ui::tokens::theme(rt.state.config(), true).em(ccm_ui::tokens::ems::MENU_LIST);
    let list = rect(rt, "menu-items");
    assert!((list[3] - cap).abs() <= 0.5, "the list stops at max-h-64 ({cap}): {list:?}");
    let menu = rect(rt, "menu");
    assert!(menu[1] + menu[3] < TALL.1 / 2.0, "the menu ends well above the window's bottom: {menu:?}");
    for _ in 1..count {
        press(rt, Key::Down, Mods::default());
    }
    settle(rt);
    let last = rect(rt, &item_key(count - 1));
    let list = rect(rt, "menu-items");
    assert!(last[1] >= list[1] - 0.5 && last[1] + last[3] <= list[1] + list[3] + 0.5, "↓ scrolled the last row in: {last:?} in {list:?}");
}

#[test]
fn the_filter_rows_menus_span_the_row_under_it_however_long_their_rows() {
    let mut app = srv_core();
    let rt = &mut app.rt;
    let row = rect(rt, "filter-controls");
    for trigger in ["filter-project", "filter-tags", "filter-time", "filter-provider", "new-session"] {
        click(rt, trigger);
        settle(rt);
        let menu = rect(rt, "menu");
        assert!((menu[0] - row[0]).abs() <= 0.5 && (menu[2] - row[2]).abs() <= 0.5, "{trigger}'s menu spans {row:?}: {menu:?}");
        assert!(menu[1] >= row[1] + row[3], "{trigger}'s menu sits under the row: {menu:?}");
        escape(rt);
    }
}

#[test]
fn open_in_zed_shows_only_while_the_filter_names_one_folder() {
    let mut app = tall(inbox());
    let rt = &mut app.rt;
    assert!(!elements(rt).has("open-in-zed"));
    click(rt, "filter-project");
    let core = menu_item(rt, "core");
    click(rt, &core);
    click(rt, "open-in-zed");
    rt.frame(0.0);
    assert!(!elements(rt).has("zed-error") && !elements(rt).has("load-error"), "the opener took the folder");
}

#[test]
fn the_default_project_from_settings_filters_a_new_window() {
    let docs = work(&TestApp::read_only(), "docs-site");
    for (setting, pick) in [
        ("name:core".to_owned(), ProjectPick::Name("core".into())),
        (format!("dir:{docs}"), ProjectPick::Dir(ccm_ui::list::projects::Folder::local(docs.clone()))),
    ] {
        let default = setting.clone();
        let app = tall(inbox().settings(move |c| c.ui.default_project = default));
        let rt = &app.rt;
        assert_eq!(rt.state.filters.project.as_ref(), Some(&pick), "{setting}");
        assert!(
            rt.state.visible().all(|r| pick.admits(r, ccm_domain::backend::projects::Place::Stray, &Default::default()))
                && rt.state.visible_len() > 0,
            "{setting}"
        );
        assert!(elements(rt).has("open-in-zed"), "{setting} names one folder");
    }
}

#[test]
fn a_default_project_with_no_sessions_left_is_dropped_at_launch() {
    let app = tall(inbox().settings(|c| c.ui.default_project = "name:gone".into()));
    assert_eq!(app.rt.state.filters.project, None);
    assert_eq!(app.rt.state.visible_len(), app.rt.state.rows().len(), "the list is not filtered to nothing");
}

#[test]
fn the_default_provider_from_settings_filters_a_new_window() {
    for provider in ccm_domain::Provider::ALL {
        let app = tall(inbox().settings(move |c| c.ui.default_provider = Some(provider)));
        let rt = &app.rt;
        assert_eq!(rt.state.filters.provider, Some(provider), "{provider:?}");
        assert!(rt.state.visible().all(|r| r.provider == provider), "{provider:?}");
        let expected = rt.state.rows().iter().filter(|r| r.provider == provider).count();
        assert_eq!(rt.state.visible_len(), expected, "{provider:?}: kept even when 0 sessions match");
    }

    let mut app = tall(inbox());
    assert_eq!(app.rt.state.filters.provider, None);
    app.rt.state.save_settings(|c| c.ui.default_provider = Some(ccm_domain::Provider::Agy));
    app.rt.frame(0.0);
    assert_eq!(app.rt.state.filters.provider, None, "existing window keeps its own provider filter");
    let (_, second) = app.second_window(None);
    assert_eq!(second.state.filters.provider, Some(ccm_domain::Provider::Agy), "new window seeds from defaultProvider");
    assert!(second.state.visible().all(|r| r.provider == ccm_domain::Provider::Agy) && second.state.visible_len() > 0);
}

#[test]
fn while_the_provider_narrows_the_project_menu_lists_its_projects_and_the_pick() {
    let mut app = tall(inbox());
    let agy_project = app.listed("agy-tool-cards").project;
    let rt = &mut app.rt;
    pick_provider(rt, "Antigravity (agy)");
    click(rt, "filter-project");
    assert_eq!(labels(rt), ["All folders".to_owned(), agy_project], "only the Agy session's project");
    escape(rt);
    pick_provider(rt, "All providers");
    click(rt, "filter-project");
    let docs = menu_item(rt, "docs-site");
    click(rt, &docs);
    pick_provider(rt, "Antigravity (agy)");
    click(rt, "filter-project");
    assert!(labels(rt).contains(&"docs-site".to_owned()), "the pick stays offered: {:?}", labels(rt));
}
