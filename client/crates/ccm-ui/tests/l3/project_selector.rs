//! The project selector through its real controls: type-to-filter (a name, or a folder once the query holds `/`),
//! ↑/↓/Return, names by name with each folder as the row's tooltip, folders under a header only where a name collides,
//! the pick pinned on top over a rule, a long list scrolling inside its `max-h-64` cap, the default from Settings, and
//! Open in Zed beside it.

use ccm_core::Command;
use ccm_core::fake::ScenarioData;
use ccm_domain::Provider;
use ccm_ui::list::ProjectPick;
use ccm_ui::state::MenuItem;
use ccm_ui::state::menus::item_key;
use rune::{Key, Mods};

use crate::session_filters::{inbox_on, labels, pick_provider};
use crate::session_rows::ns;
use crate::support::{TALL, click, data, elements, escape, menu_item, press, rect, sent, settle, type_text};

fn inbox() -> rune::Runtime<ccm_ui::State> {
    inbox_on(data("inbox")).1
}

fn shown(rt: &rune::Runtime<ccm_ui::State>) -> Vec<String> {
    elements(rt).session_rows()
}

fn items(rt: &rune::Runtime<ccm_ui::State>) -> Vec<MenuItem> {
    let Some(menu) = rt.state.open_menu_kind() else { panic!("no menu") };
    rt.state.menu_items(menu)
}

/// `inbox` with two of core's sessions moved to `/srv/core`, so two folders share the name.
fn srv_core() -> ScenarioData {
    let mut d = data("inbox");
    for r in d.rows.iter_mut().filter(|r| r.project == "core").take(2) {
        r.cwd = Some("/srv/core".into());
    }
    d
}

/// `inbox` spread over nine projects, core in two folders: more rows than the project menu's list shows at once.
pub fn crowded_projects(d: &mut ScenarioData) {
    let names = [
        (0x101, "web-app"),
        (0x102, "settings-ui"),
        (0x103, "oauth"),
        (0x107, "docs-site"),
        (0x108, "link-check"),
        (0x109, "search-guide"),
        (0x10b, "crash-lab"),
        (0x10c, "tokens"),
    ];
    for (n, name) in names {
        let Some(r) = d.rows.iter_mut().find(|r| r.id.as_str() == ns(n)) else { panic!("no {n:x}") };
        (r.project, r.cwd) = (name.to_owned(), Some(format!("/fake/code/{name}")));
    }
    let Some(r) = d.rows.iter_mut().find(|r| r.id.as_str() == ns(0x105)) else { panic!("no 0x105") };
    r.cwd = Some("/fake/work/core".into());
}

#[test]
fn the_project_selector_filters_as_you_type_and_works_from_the_keyboard() {
    let mut rt = inbox();
    click(&mut rt, "filter-project");
    assert_eq!(labels(&rt), ["All projects", "core", "docs-site", "web-app"], "one entry a name, by name");
    type_text(&mut rt, "DOC");
    assert_eq!(labels(&rt), ["docs-site"]);
    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(rt.state.open_menu_kind(), None);
    assert_eq!(rt.state.filters.project, Some(ProjectPick::Name("docs-site".into())));
    assert!(rt.state.visible().all(|r| r.project == "docs-site"));
    assert_eq!(elements(&rt).text("project-label"), Some("docs-site"));
    click(&mut rt, "filter-project");
    assert_eq!(labels(&rt)[..2], ["docs-site".to_owned(), "All projects".to_owned()], "the pick pinned on top");
    press(&mut rt, Key::Down, Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(rt.state.filters.project, None);
    assert_eq!(shown(&rt).len(), 12);
}

#[test]
fn a_project_name_two_folders_share_splits_into_its_folders_under_its_name() {
    let (_, mut rt) = inbox_on(srv_core());
    click(&mut rt, "filter-project");
    assert_eq!(labels(&rt), ["All projects", "/fake/code/core", "/srv/core", "docs-site", "web-app"]);
    assert_eq!(elements(&rt).text_in("menu-section-1", "section-name"), Some("CORE"), "a header over the name's folders");
    assert!(elements(&rt).has("menu-rule-3"), "a rule closes the section before docs-site");
    assert!(items(&rt).iter().all(|i| i.detail.is_none()), "no path beside any name");
    type_text(&mut rt, "/srv");
    assert_eq!(labels(&rt), ["/srv/core"], "a query holding / searches folders");
    for _ in 0.."/srv".len() {
        press(&mut rt, Key::Backspace, Mods::default());
    }
    type_text(&mut rt, "srv");
    assert_eq!(labels(&rt), Vec::<String>::new(), "a plain word matches names only");
    for _ in 0.."srv".len() {
        press(&mut rt, Key::Backspace, Mods::default());
    }
    let srv = menu_item(&rt, "/srv/core");
    click(&mut rt, &srv);
    assert_eq!(rt.state.filters.project, Some(ProjectPick::Dir("/srv/core".into())));
    assert_eq!(elements(&rt).text("project-label"), Some("core · /srv/core"));
}

#[test]
fn a_project_with_one_folder_lists_its_name_alone_with_the_folder_as_its_tooltip() {
    let mut rt = inbox();
    click(&mut rt, "filter-project");
    assert!(items(&rt).iter().all(|i| i.detail.is_none()));
    let help = |key: &str| rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.help);
    assert_eq!(help("menu-item-1").as_deref(), Some("/fake/code/core"), "core's folder");
    assert_eq!(help("menu-item-0"), None, "All projects names no folder");
}

#[test]
fn the_pick_pinned_on_top_is_ruled_off_from_the_rest() {
    let mut rt = inbox();
    click(&mut rt, "filter-project");
    let docs = menu_item(&rt, "docs-site");
    click(&mut rt, &docs);
    click(&mut rt, "filter-project");
    assert_eq!(labels(&rt)[..2], ["docs-site".to_owned(), "All projects".to_owned()]);
    assert!(items(&rt)[1].divider);
    let (top, rule, next) = (rect(&rt, "menu-item-0"), rect(&rt, "menu-rule-1"), rect(&rt, "menu-item-1"));
    assert!(top[1] + top[3] <= rule[1] && rule[1] + rule[3] <= next[1], "the rule between them: {top:?} {rule:?} {next:?}");

    let (_, mut rt) = inbox_on(srv_core());
    click(&mut rt, "filter-project");
    let srv = menu_item(&rt, "/srv/core");
    click(&mut rt, &srv);
    click(&mut rt, "filter-project");
    assert_eq!(labels(&rt)[..3], ["/srv/core".to_owned(), "All projects".to_owned(), "/fake/code/core".to_owned()]);
    assert_eq!(items(&rt)[0].section, None, "the pinned folder leaves its section");
    assert!(elements(&rt).has("menu-rule-1"));
    assert_eq!(elements(&rt).text_in("menu-section-2", "section-name"), Some("CORE"), "which still heads the other folder");
}

#[test]
fn a_long_project_list_scrolls_inside_its_capped_list() {
    let mut d = data("inbox");
    crowded_projects(&mut d);
    let (_, mut rt) = inbox_on(d);
    click(&mut rt, "filter-project");
    let count = items(&rt).len();
    assert_eq!(count, 11, "{:?}", labels(&rt));
    let cap = ccm_ui::tokens::theme(rt.state.config(), true).em(ccm_ui::tokens::ems::MENU_LIST);
    let list = rect(&rt, "menu-items");
    assert!((list[3] - cap).abs() <= 0.5, "the list stops at max-h-64 ({cap}): {list:?}");
    let menu = rect(&rt, "menu");
    assert!(menu[1] + menu[3] < TALL.1 / 2.0, "the menu ends well above the window's bottom: {menu:?}");
    for _ in 1..count {
        press(&mut rt, Key::Down, Mods::default());
    }
    settle(&mut rt);
    let last = rect(&rt, &item_key(count - 1));
    let list = rect(&rt, "menu-items");
    assert!(last[1] >= list[1] - 0.5 && last[1] + last[3] <= list[1] + list[3] + 0.5, "↓ scrolled the last row in: {last:?} in {list:?}");
}

#[test]
fn open_in_zed_shows_only_while_the_filter_names_one_folder_and_reports_a_failure() {
    let (backend, mut rt) = inbox_on(data("inbox"));
    assert!(!elements(&rt).has("open-in-zed"));
    click(&mut rt, "filter-project");
    let core = menu_item(&rt, "core");
    click(&mut rt, &core);
    click(&mut rt, "open-in-zed");
    assert_eq!(backend.zed_opens(), ["/fake/code/core"]);
    backend.fail_zed(Some("Zed isn't installed".into()));
    click(&mut rt, "open-in-zed");
    rt.frame(0.0);
    assert_eq!(elements(&rt).text("zed-error"), Some("Zed isn't installed"), "under the filters");
    assert!(!elements(&rt).has("load-error"), "not as the main pane's notice");
    let opens = sent(&backend, |c| matches!(c, Command::OpenInZed { .. }).then_some(()));
    assert_eq!(opens.len(), 2);
}

#[test]
fn the_default_project_from_settings_filters_a_new_window() {
    for (setting, pick) in
        [("name:core", ProjectPick::Name("core".into())), ("dir:/fake/code/docs-site", ProjectPick::Dir("/fake/code/docs-site".into()))]
    {
        let mut d = data("inbox");
        d.settings.ui.default_project = setting.into();
        let (_, rt) = inbox_on(d);
        assert_eq!(rt.state.filters.project.as_ref(), Some(&pick), "{setting}");
        assert!(rt.state.visible().all(|r| pick.admits(r)) && rt.state.visible_len() > 0, "{setting}");
        assert!(elements(&rt).has("open-in-zed"), "{setting} names one folder");
    }
}

#[test]
fn a_default_project_with_no_sessions_left_is_dropped_at_launch() {
    let mut d = data("inbox");
    d.settings.ui.default_project = "name:gone".into();
    let (_, rt) = inbox_on(d);
    assert_eq!(rt.state.filters.project, None);
    assert_eq!(rt.state.visible_len(), 12, "the list is not filtered to nothing");
}

#[test]
fn while_the_provider_narrows_the_project_menu_lists_its_projects_and_the_pick() {
    let mut d = data("inbox");
    let Some(links) = d.rows.iter_mut().find(|r| r.id.as_str() == ns(0x108)) else { panic!("no 0x108") };
    links.provider = Provider::Claude;
    let (_, mut rt) = inbox_on(d);
    pick_provider(&mut rt, "Antigravity (agy)");
    click(&mut rt, "filter-project");
    assert!(!labels(&rt).contains(&"docs-site".to_owned()), "docs-site has no Agy session: {:?}", labels(&rt));
    assert!(labels(&rt).contains(&"core".to_owned()) && labels(&rt).contains(&"web-app".to_owned()));
    escape(&mut rt);
    pick_provider(&mut rt, "All providers");
    click(&mut rt, "filter-project");
    let docs = menu_item(&rt, "docs-site");
    click(&mut rt, &docs);
    pick_provider(&mut rt, "Antigravity (agy)");
    click(&mut rt, "filter-project");
    assert!(labels(&rt).contains(&"docs-site".to_owned()), "the pick stays offered: {:?}", labels(&rt));
}
