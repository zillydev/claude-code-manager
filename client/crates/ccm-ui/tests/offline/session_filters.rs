//! The list's filters through their real controls: the provider menu behind the layers glyph, the tag menu (any-of,
//! archived tags on request), the time menu behind the clock, the sort header, the one ✕ and the name box's own, and every
//! control fitting the narrowest sidebar. The project selector has its own file, `project_selector.rs`.

use ccm_domain::Provider;
use ccm_ui::list::filter::last_turn_ms;
use ccm_ui::list::{Column, Sort, TimeWindow};

use crate::support::{LONG_TAG, Seed, TALL, TestApp, click, elements, escape, focused, inbox, menu_item, rect, rect_in, settle, type_text};
use crate::test_app::NOW_MS;

const DAY: i64 = 86_400_000;

pub fn tall(seed: Seed) -> TestApp {
    seed.size(TALL).start()
}

fn shown(rt: &rune::Runtime<ccm_ui::WindowShell>) -> Vec<String> {
    elements(rt).session_rows()
}

fn providers(rt: &rune::Runtime<ccm_ui::WindowShell>) -> Vec<Provider> {
    rt.state.session().visible().map(|r| r.provider).collect()
}

/// How many listed rows are `provider`'s.
fn listed(app: &TestApp, provider: Provider) -> usize {
    app.rt.state.session().rows().iter().filter(|r| r.provider == provider).count()
}

/// Picks `label` ("All providers", "Claude Code", "Antigravity (agy)") from the provider menu.
pub fn pick_provider(rt: &mut rune::Runtime<ccm_ui::WindowShell>, label: &str) {
    click(rt, "filter-provider");
    let item = menu_item(rt, label);
    click(rt, &item);
}

/// The open menu's item labels, in order.
pub fn labels(rt: &rune::Runtime<ccm_ui::WindowShell>) -> Vec<String> {
    let Some(menu) = rt.state.session().open_menu_kind() else { panic!("no menu") };
    rt.state.session().menu_items(menu).into_iter().map(|i| i.label).collect()
}

#[test]
fn the_provider_menu_shows_one_cli_or_both_and_its_glyph_says_which() {
    let mut app = tall(inbox());
    let (all, agy, claude) = (app.rt.state.session().rows().len(), listed(&app, Provider::Agy), listed(&app, Provider::Claude));
    let rt = &mut app.rt;
    assert!(!elements(rt).has("filters-clear"), "no ✕ while nothing filters");
    assert_eq!(elements(rt).label_in("pane-sessions", "filter-provider"), Some("Provider: All providers"));
    pick_provider(rt, "Antigravity (agy)");
    assert_eq!(providers(rt), vec![Provider::Agy; agy]);
    assert!(elements(rt).has("filters-clear"));
    assert_eq!(elements(rt).label_in("filter-provider", "provider"), Some("agy"), "the trigger shows the CLI it lists");
    pick_provider(rt, "Claude Code");
    assert!(providers(rt).iter().all(|p| *p == Provider::Claude) && providers(rt).len() == claude);
    pick_provider(rt, "All providers");
    assert_eq!(rt.state.session().visible_len(), all);
    assert!(!elements(rt).has("filters-clear"));
}

#[test]
fn the_tag_menu_filters_by_any_of_its_tags_and_offers_archived_ones_on_request() {
    let mut app = tall(inbox());
    let rt = &mut app.rt;
    click(rt, "filter-tags");
    assert_eq!(focused(rt).as_deref(), Some("menu-query"), "typing filters the tags");
    assert_eq!(labels(rt), ["bug", "feature", "docs", LONG_TAG], "q3 is archived");
    click(rt, "menu-archived");
    assert!(labels(rt).contains(&"q3".to_owned()));
    let bug = menu_item(rt, "bug");
    click(rt, &bug);
    assert_eq!(rt.state.session().open_menu_kind(), Some(ccm_ui::state::Menu::Tags), "a tag pick keeps the menu open");
    let feature = menu_item(rt, "feature");
    click(rt, &feature);
    assert_eq!(labels(rt)[..2], ["bug".to_owned(), "feature".to_owned()], "picked tags pinned on top");
    escape(rt);
    assert_eq!(rt.state.session().open_menu_kind(), None);
    let mut rows: Vec<String> = rt.state.session().visible().map(|r| r.id.to_string()).collect();
    rows.sort();
    let mut want: Vec<String> =
        ["inbox/login", "inbox/dark", "inbox/store", "inbox/long-names"].iter().map(|n| app.id(n).to_owned()).collect();
    want.sort();
    assert_eq!(rows, want);
    assert_eq!(elements(&app.rt).text_in("filter-tags", "value"), Some("Tags · 2"));
}

#[test]
fn the_tag_menu_rules_off_its_pinned_picks_and_heads_archived_tags_with_their_own_section() {
    let mut app = tall(inbox());
    let rt = &mut app.rt;
    click(rt, "filter-tags");
    click(rt, "menu-archived");
    let archived = labels(rt).iter().position(|l| l == "q3").expect("q3 listed once shown");
    assert_eq!(archived, labels(rt).len() - 1, "archived tags come last");
    assert!(elements(rt).has(&format!("menu-section-{archived}")), "under the Archived header");
    assert_eq!(elements(rt).text_in(&format!("menu-section-{archived}"), "section-name"), Some("ARCHIVED"));
    assert!(!elements(rt).has("menu-rule-1"), "no rule while nothing is pinned");
    for tag in ["feature", "q3"] {
        let item = menu_item(rt, tag);
        click(rt, &item);
    }
    assert_eq!(labels(rt)[..3], ["feature".to_owned(), "q3".to_owned(), "bug".to_owned()], "picks pinned in tag order");
    assert!(elements(rt).has("menu-rule-2"), "a rule under the pinned block");
    assert_eq!(elements(rt).text_in("menu-item-1", "detail"), Some("archived"), "a pinned archived tag says so");
    assert!(!labels(rt)[2..].contains(&"q3".to_owned()), "and leaves the Archived section");
    click(rt, "menu-archived");
    assert!(labels(rt).contains(&"q3".to_owned()), "a picked archived tag stays while archived ones are hidden");
}

/// How many rows each window keeps at the backend's clock, as the filter reads them.
fn within(app: &TestApp, window: TimeWindow) -> usize {
    let now = app.now_ms();
    app.rt.state.session().rows().iter().filter(|r| window.admits(last_turn_ms(r), now)).count()
}

#[test]
fn the_clock_menu_keeps_sessions_whose_last_turn_falls_within_its_window() {
    let mut app = tall(inbox().clock(NOW_MS + 6 * DAY));
    let all = app.rt.state.session().rows().len();
    let counts: Vec<usize> = [TimeWindow::Day, TimeWindow::Week, TimeWindow::Month].into_iter().map(|w| within(&app, w)).collect();
    assert!(counts[0] < counts[1], "the fixtures are a few days old, the demo sessions older: {counts:?}");
    let pick = |rt: &mut rune::Runtime<ccm_ui::WindowShell>, label: &str| {
        click(rt, "filter-time");
        let item = menu_item(rt, label);
        click(rt, &item);
    };
    pick(&mut app.rt, "Last 24 hours");
    assert_eq!((app.rt.state.session().filters.window, app.rt.state.session().visible_len()), (Some(TimeWindow::Day), counts[0]));
    assert_eq!(elements(&app.rt).label_in("pane-sessions", "filter-time"), Some("Time: Last 24 hours"), "the clock says its window");
    pick(&mut app.rt, "Last 7 days");
    assert_eq!(app.rt.state.session().visible_len(), counts[1]);
    pick(&mut app.rt, "Last 30 days");
    assert_eq!(app.rt.state.session().visible_len(), counts[2]);
    pick(&mut app.rt, "Any time");
    assert_eq!(app.rt.state.session().visible_len(), all);
}

fn last_day() -> TestApp {
    let mut app = tall(inbox());
    click(&mut app.rt, "filter-time");
    let day = menu_item(&app.rt, "Last 24 hours");
    click(&mut app.rt, &day);
    app
}

#[test]
fn pump_until_checks_the_timer_frame_before_the_list_refreshes() {
    let mut app = last_day();
    let before = app.rt.state.session().visible_len();
    let oldest = app.rt.state.session().visible().map(last_turn_ms).min().expect("a session in the last day");
    // The timer frame renders before the backend clock advances. The next poll sees the expiry and drops the row.
    app.pump_until("the oldest row to expire", |rt| {
        assert_eq!(rt.state.session().visible_len(), before, "pump_until must check the timer frame before rendering another frame");
        !TimeWindow::Day.admits(oldest, rt.state.shared().now_ms())
    });
    app.rt.frame(0.0);
    assert!(app.rt.state.session().visible_len() < before);
}

#[test]
fn the_time_filter_lets_a_row_go_once_it_ages_out_of_the_window() {
    let mut app = last_day();
    let before = app.rt.state.session().visible_len();
    assert_eq!(before, within(&app, TimeWindow::Day));
    app.advance_clock(DAY);
    app.rt.frame(0.0);
    let left = within(&app, TimeWindow::Day);
    assert!(left < before, "a day on, the captured sessions aged out: {left} of {before}");
    assert_eq!(app.rt.state.session().visible_len(), left, "the list let them go though nothing else in it changed");
}

#[test]
fn the_sort_header_sorts_by_a_column_and_flips_it_on_a_second_press() {
    let mut app = inbox().start();
    let rt = &mut app.rt;
    let says = |rt: &rune::Runtime<ccm_ui::WindowShell>, column: Column| {
        let tree = elements(rt);
        let label = tree.text_in(column.key(), "label")?;
        Some(tree.text_in(column.key(), "sort-arrow").map_or_else(|| label.to_owned(), |arrow| format!("{label} {arrow}")))
    };
    assert_eq!(says(rt, Column::Updated).as_deref(), Some("Updated ↓"), "newest first");
    let titles = |rt: &rune::Runtime<ccm_ui::WindowShell>| -> Vec<String> {
        shown(rt).iter().filter_map(|id| elements(rt).text_in(&format!("session:{id}"), "title").map(str::to_lowercase)).collect()
    };
    click(rt, Column::Title.key());
    assert_eq!(rt.state.session().sort, Sort { column: Column::Title, descending: true });
    settle(rt);
    let mut z_to_a = titles(rt);
    z_to_a.sort_by(|a, b| b.cmp(a));
    assert_eq!(titles(rt), z_to_a);
    assert_eq!(says(rt, Column::Title).as_deref(), Some("Title ↓"));
    assert_eq!(says(rt, Column::Updated).as_deref(), Some("Updated"), "only the sorted column has an arrow");
    click(rt, Column::Title.key());
    settle(rt);
    let mut a_to_z = titles(rt);
    a_to_z.sort();
    assert_eq!(titles(rt), a_to_z);
    assert_eq!(says(rt, Column::Title).as_deref(), Some("Title ↑"));
    assert!(!elements(rt).has("filters-clear"), "a sort is not a filter");
}

#[test]
fn one_x_clears_every_filter_and_the_name_box() {
    let mut app = tall(inbox());
    let all = app.rt.state.session().rows().len();
    let rt = &mut app.rt;
    pick_provider(rt, "Claude Code");
    click(rt, "filter-time");
    let day = menu_item(rt, "Last 24 hours");
    click(rt, &day);
    click(rt, "session-filter");
    type_text(rt, "sentence");
    assert!(rt.state.session().visible_len() < all);
    click(rt, "filters-clear");
    assert!(rt.state.session().filters.is_empty() && rt.state.session().filters.text.text.is_empty());
    assert_eq!(rt.state.session().visible_len(), all);
    assert!(!elements(rt).has("filters-clear"));
}

#[test]
fn the_name_boxs_x_clears_only_its_text_and_keeps_the_other_filters() {
    let mut app = tall(inbox());
    let rt = &mut app.rt;
    pick_provider(rt, "Claude Code");
    let claude = rt.state.session().visible_len();
    click(rt, "session-filter");
    assert!(!elements(rt).has("session-filter-clear"), "no ✕ in an empty name box");
    let empty = rect(rt, "session-filter-box");
    type_text(rt, "sentence");
    assert!(rt.state.session().visible_len() < claude);
    let (field, clear) = (rect(rt, "session-filter"), rect(rt, "session-filter-clear"));
    assert!(field[0] + field[2] <= clear[0], "the text ends before the ✕: {field:?} beside {clear:?}");
    let boxed = rect(rt, "session-filter-box");
    assert!(clear[0] + clear[2] <= boxed[0] + boxed[2], "the ✕ sits inside the box: {clear:?} in {boxed:?}");
    assert_eq!(boxed[3], empty[3], "the ✕ leaves the box's height alone");
    click(rt, "session-filter-clear");
    assert_eq!(rt.state.session().filters.text.text, "");
    assert_eq!(rt.state.session().filters.provider, Some(Provider::Claude), "the provider filter stays");
    assert_eq!(rt.state.session().visible_len(), claude, "the list widens back to the provider's sessions");
    assert!(!elements(rt).has("session-filter-clear") && elements(rt).has("filters-clear"));
    assert_eq!(focused(rt).as_deref(), Some("session-filter"), "the name box keeps focus");
    type_text(rt, "x");
    assert_eq!(rt.state.session().filters.text.text, "x", "typing goes on in the box");
}

/// A press and release at `(x, y)`, then a frame past the double-click interval.
fn press_at(rt: &mut rune::Runtime<ccm_ui::WindowShell>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    let past_double_click = rt.double_click_interval + 0.01;
    rt.frame(past_double_click);
}

#[test]
fn a_press_on_the_name_boxs_padding_focuses_the_field_and_typing_lands_in_it() {
    let mut app = tall(inbox());
    let rt = &mut app.rt;
    let boxed = rect(rt, "session-filter-box");
    let right_edge = (boxed[0] + boxed[2] - 1.0, boxed[1] + boxed[3] / 2.0);
    press_at(rt, right_edge.0, right_edge.1);
    assert_eq!(focused(rt).as_deref(), Some("session-filter"), "a press inside the box's right edge focuses the empty field");
    assert_eq!(rt.cursor(), rune::Cursor::Text, "the box's padding shows the text cursor");
    press_at(rt, right_edge.0, right_edge.1);
    assert_eq!(focused(rt).as_deref(), Some("session-filter"), "and a second press keeps it");
    type_text(rt, "sen");
    let (boxed, clear) = (rect(rt, "session-filter-box"), rect(rt, "session-filter-clear"));
    press_at(rt, clear[0] + clear[2] / 2.0, boxed[1] + 1.0);
    assert_eq!(focused(rt).as_deref(), Some("session-filter"), "a press above the ✕ keeps the filled field focused");
    assert_eq!(rt.state.session().filters.text.text, "sen", "and misses the ✕");
    type_text(rt, "t");
    assert_eq!(rt.state.session().filters.text.text, "sent");
    rt.pointer_move(clear[0] + clear[2] / 2.0, clear[1] + clear[3] / 2.0);
    rt.frame(0.0);
    assert_eq!(rt.cursor(), rune::Cursor::Pointer, "the ✕ shows the pointing hand");
}

#[test]
fn the_two_xs_say_on_hover_what_each_clears() {
    let mut app = tall(inbox());
    let rt = &mut app.rt;
    pick_provider(rt, "Claude Code");
    click(rt, "session-filter");
    type_text(rt, "sentence");
    let help = |rt: &rune::Runtime<ccm_ui::WindowShell>, key: &str| {
        rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key)).and_then(|e| e.help)
    };
    assert_eq!(help(rt, "session-filter-clear").as_deref(), Some("Clear the name filter"));
    assert_eq!(help(rt, "filters-clear").as_deref(), Some("Clear every filter"));
}

#[test]
fn every_control_fits_the_narrowest_sidebar() {
    let mut app = tall(inbox());
    let rt = &mut app.rt;
    click(rt, "filter-project");
    let core = menu_item(rt, "core");
    click(rt, &core);
    pick_provider(rt, "Antigravity (agy)");
    crate::support::drag(rt, "sidebar-handle", -400.0);
    assert_eq!(rt.state.session().sidebar.width(), ccm_ui::tokens::layout::SIDEBAR_MIN);
    let all = rt.elements();
    let edge = |key: &str| all.iter().find(|e| e.key.as_deref() == Some(key)).map(|e| e.rect[0] + e.rect[2]);
    let Some(sidebar) = edge("sidebar") else { panic!("no sidebar") };
    let sorts = Column::ALL.map(Column::key);
    let controls = [
        "open-settings",
        "sidebar-collapse",
        "new-session",
        "filter-project",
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
    let (column, arrow) = (rect(rt, Column::Updated.key()), rect_in(rt, Column::Updated.key(), "sort-arrow"));
    assert!(arrow[2] > 0.0 && arrow[0] + arrow[2] <= column[0] + column[2], "the sort direction stays in view: {arrow:?} in {column:?}");
}
