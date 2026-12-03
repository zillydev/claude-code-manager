//! The list's filters through their real controls: the provider menu behind the layers glyph, the tag menu (any-of,
//! archived tags on request), the time menu behind the clock, the sort header, the one ✕, the project selector
//! (type-to-filter, ↑/↓/Return, the pick pinned on top, folders only where a name collides, the default from Settings)
//! and Open in Zed beside it.

use std::sync::Arc;

use ccm_core::{Command, FakeBackend};
use ccm_domain::Provider;
use ccm_ui::list::filter::last_turn_ms;
use ccm_ui::list::{Column, ProjectPick, Sort, TimeWindow};
use rune::{Key, Mods};

use crate::session_rows::ns;
use crate::support::{
    TALL, click, data, elements, escape, focused, menu_item, press, rect, rect_in, runtime_with, sent, settle, type_text,
};

fn inbox_on(d: ccm_core::fake::ScenarioData) -> (Arc<FakeBackend>, rune::Runtime<ccm_ui::State>) {
    let backend = Arc::new(FakeBackend::from_data(d));
    let rt = runtime_with(Arc::clone(&backend), TALL, true);
    (backend, rt)
}

fn inbox() -> rune::Runtime<ccm_ui::State> {
    inbox_on(data("inbox")).1
}

fn shown(rt: &rune::Runtime<ccm_ui::State>) -> Vec<String> {
    elements(rt).session_rows()
}

fn providers(rt: &rune::Runtime<ccm_ui::State>) -> Vec<Provider> {
    rt.state.visible().map(|r| r.provider).collect()
}

/// Picks `label` ("All providers", "Claude Code", "Antigravity (agy)") from the provider menu.
pub fn pick_provider(rt: &mut rune::Runtime<ccm_ui::State>, label: &str) {
    click(rt, "filter-provider");
    let item = menu_item(rt, label);
    click(rt, &item);
}

fn labels(rt: &rune::Runtime<ccm_ui::State>) -> Vec<String> {
    let Some(menu) = rt.state.open_menu_kind() else { panic!("no menu") };
    rt.state.menu_items(menu).into_iter().map(|i| i.label).collect()
}

#[test]
fn the_provider_menu_shows_one_cli_or_both_and_its_glyph_says_which() {
    let mut rt = inbox();
    assert!(!elements(&rt).has("filters-clear"), "no ✕ while nothing filters");
    assert_eq!(elements(&rt).label_in("pane-sessions", "filter-provider"), Some("Provider: All providers"));
    pick_provider(&mut rt, "Antigravity (agy)");
    assert_eq!(providers(&rt), [Provider::Agy; 4]);
    assert!(elements(&rt).has("filters-clear"));
    assert_eq!(elements(&rt).label_in("filter-provider", "provider"), Some("agy"), "the trigger shows the CLI it lists");
    pick_provider(&mut rt, "Claude Code");
    assert!(providers(&rt).iter().all(|p| *p == Provider::Claude) && providers(&rt).len() == 8);
    pick_provider(&mut rt, "All providers");
    assert_eq!(shown(&rt).len(), 12);
    assert!(!elements(&rt).has("filters-clear"));
}

#[test]
fn the_tag_menu_filters_by_any_of_its_tags_and_offers_archived_ones_on_request() {
    let mut rt = inbox();
    click(&mut rt, "filter-tags");
    assert_eq!(focused(&rt).as_deref(), Some("menu-query"), "typing filters the tags");
    assert_eq!(labels(&rt), ["bug", "feature", "docs", "needs-a-long-investigation-before-the-release"], "q3 is archived");
    click(&mut rt, "menu-archived");
    assert!(labels(&rt).contains(&"q3".to_owned()));
    let bug = menu_item(&rt, "bug");
    click(&mut rt, &bug);
    assert_eq!(rt.state.open_menu_kind(), Some(ccm_ui::state::Menu::Tags), "a tag pick keeps the menu open");
    let feature = menu_item(&rt, "feature");
    click(&mut rt, &feature);
    assert_eq!(labels(&rt)[..2], ["bug".to_owned(), "feature".to_owned()], "picked tags pinned on top");
    escape(&mut rt);
    assert_eq!(rt.state.open_menu_kind(), None);
    let mut rows = shown(&rt);
    rows.sort();
    assert_eq!(rows, [ns(0x101), ns(0x106), ns(0x10a), ns(0x10b)]);
    assert_eq!(elements(&rt).text_in("filter-tags", "value"), Some("Tags · 2"));
}

#[test]
fn the_clock_menu_keeps_sessions_whose_last_turn_falls_within_its_window() {
    let mut d = data("inbox");
    let day = 86_400_000;
    for (n, back) in [(0x102, 2 * day), (0x106, 10 * day), (0x107, 40 * day)] {
        let Some(r) = d.rows.iter_mut().find(|r| r.id.as_str() == ns(n)) else { panic!("no {n:x}") };
        r.last_event_ms = r.last_event_ms.map(|t| t - back);
    }
    let (_, mut rt) = inbox_on(d);
    let pick = |rt: &mut rune::Runtime<ccm_ui::State>, label: &str| {
        click(rt, "filter-time");
        let item = menu_item(rt, label);
        click(rt, &item);
    };
    pick(&mut rt, "Last 24 hours");
    assert_eq!((rt.state.filters.window, shown(&rt).len()), (Some(TimeWindow::Day), 9));
    assert_eq!(elements(&rt).label_in("pane-sessions", "filter-time"), Some("Time: Last 24 hours"), "the clock says its window");
    pick(&mut rt, "Last 7 days");
    assert_eq!(shown(&rt).len(), 10);
    pick(&mut rt, "Last 30 days");
    assert_eq!(shown(&rt).len(), 11);
    pick(&mut rt, "Any time");
    assert_eq!(shown(&rt).len(), 12);
}

#[test]
fn the_time_filter_lets_a_row_go_once_it_ages_out_of_the_window() {
    let (backend, mut rt) = inbox_on(data("inbox"));
    click(&mut rt, "filter-time");
    let day = menu_item(&rt, "Last 24 hours");
    click(&mut rt, &day);
    assert_eq!(shown(&rt).len(), 12, "every inbox turn is within the hour");
    backend.advance_clock(25 * 3_600_000);
    rt.frame(0.0);
    let now = ccm_core::Backend::now_ms(&*backend);
    let within = rt.state.rows().iter().filter(|r| TimeWindow::Day.admits(last_turn_ms(r), now)).count();
    assert!(within < 12, "a day on, the scenario's settled rows aged out");
    assert_eq!(shown(&rt).len(), within, "the list let them go though nothing else in it changed");
}

#[test]
fn the_sort_header_sorts_by_a_column_and_flips_it_on_a_second_press() {
    let mut rt = inbox();
    let says = |rt: &rune::Runtime<ccm_ui::State>, column: Column| {
        let tree = elements(rt);
        let label = tree.text_in(column.key(), "label")?;
        Some(tree.text_in(column.key(), "sort-arrow").map_or_else(|| label.to_owned(), |arrow| format!("{label} {arrow}")))
    };
    assert_eq!(says(&rt, Column::Updated).as_deref(), Some("Updated ↓"), "newest first");
    let titles = |rt: &rune::Runtime<ccm_ui::State>| -> Vec<String> {
        shown(rt).iter().filter_map(|id| elements(rt).text_in(&format!("session:{id}"), "title").map(str::to_lowercase)).collect()
    };
    click(&mut rt, Column::Title.key());
    assert_eq!(rt.state.sort, Sort { column: Column::Title, descending: true });
    settle(&mut rt);
    let mut z_to_a = titles(&rt);
    z_to_a.sort_by(|a, b| b.cmp(a));
    assert_eq!(titles(&rt), z_to_a);
    assert_eq!(says(&rt, Column::Title).as_deref(), Some("Title ↓"));
    assert_eq!(says(&rt, Column::Updated).as_deref(), Some("Updated"), "only the sorted column has an arrow");
    click(&mut rt, Column::Title.key());
    settle(&mut rt);
    let mut a_to_z = titles(&rt);
    a_to_z.sort();
    assert_eq!(titles(&rt), a_to_z);
    assert_eq!(says(&rt, Column::Title).as_deref(), Some("Title ↑"));
    assert!(!elements(&rt).has("filters-clear"), "a sort is not a filter");
}

#[test]
fn one_x_clears_every_filter_and_the_name_box() {
    let mut rt = inbox();
    pick_provider(&mut rt, "Claude Code");
    click(&mut rt, "filter-time");
    let day = menu_item(&rt, "Last 24 hours");
    click(&mut rt, &day);
    click(&mut rt, "session-filter");
    type_text(&mut rt, "fix");
    assert!(shown(&rt).len() < 12);
    click(&mut rt, "filters-clear");
    assert!(rt.state.filters.is_empty() && rt.state.filters.text.text.is_empty());
    assert_eq!(shown(&rt).len(), 12);
    assert!(!elements(&rt).has("filters-clear"));
}

#[test]
fn the_project_selector_filters_as_you_type_and_works_from_the_keyboard() {
    let mut rt = inbox();
    click(&mut rt, "filter-project");
    let listed = labels(&rt);
    assert_eq!(listed.first().map(String::as_str), Some("All projects"));
    let mut projects = listed[1..].to_vec();
    projects.sort();
    assert_eq!(projects, ["core", "docs-site", "web-app"], "one entry a name, most recently used first");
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
fn a_project_name_two_folders_share_splits_into_its_folders() {
    let mut d = data("inbox");
    for r in d.rows.iter_mut().filter(|r| r.project == "core").take(2) {
        r.cwd = Some("/srv/core".into());
    }
    let (_, mut rt) = inbox_on(d);
    click(&mut rt, "filter-project");
    let Some(menu) = rt.state.open_menu_kind() else { panic!("no menu") };
    let mut core: Vec<Option<String>> = rt.state.menu_items(menu).into_iter().filter(|i| i.label == "core").map(|i| i.detail).collect();
    core.sort();
    assert_eq!(core, [Some("/fake/code/core".to_owned()), Some("/srv/core".to_owned())]);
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

#[test]
fn every_control_fits_the_narrowest_sidebar() {
    let mut rt = inbox();
    pick_provider(&mut rt, "Antigravity (agy)");
    click(&mut rt, "filter-project");
    let core = menu_item(&rt, "core");
    click(&mut rt, &core);
    crate::support::drag(&mut rt, "sidebar-handle", -400.0);
    assert_eq!(rt.state.sidebar.width(), ccm_ui::tokens::layout::SIDEBAR_MIN);
    let all = rt.elements();
    let edge = |key: &str| all.iter().find(|e| e.key.as_deref() == Some(key)).map(|e| e.rect[0] + e.rect[2]);
    let Some(sidebar) = edge("sidebar") else { panic!("no sidebar") };
    let sorts = Column::ALL.map(Column::key);
    let controls = [
        "open-settings",
        "sidebar-collapse",
        "new-session-split",
        "filter-project",
        "open-in-zed",
        "filter-tags",
        "filter-time",
        "filter-provider",
        "filters-clear",
        "list-footer",
    ];
    for key in controls.into_iter().chain(sorts) {
        let Some(right) = edge(key) else { panic!("no {key}") };
        assert!(right <= sidebar, "{key} ends at {right}, past the sidebar's {sidebar}");
    }
    let (column, arrow) = (rect(&rt, Column::Updated.key()), rect_in(&rt, Column::Updated.key(), "sort-arrow"));
    assert!(arrow[2] > 0.0 && arrow[0] + arrow[2] <= column[0] + column[2], "the sort direction stays in view: {arrow:?} in {column:?}");
}
