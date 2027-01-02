//! The find field's popup at its caret over `inbox`: operators, then each operator family's values from
//! what the app knows, taken with ↑/↓, Tab and Return or a click; Escape closes it before anything else; and the
//! MiniCalendar for `before:`/`after:`, browsed by month, whose day goes into the query.

use ccm_ui::WindowShell;
use ccm_ui::search::calendar::{Day, Month};
use rune::{Key, Mods, Runtime};

use crate::support::{LONG_TAG, TALL, TestApp, click, cmd, elements, escape, focused, press, rect, type_text};

fn inbox() -> TestApp {
    let mut app = crate::support::inbox().size(TALL).start();
    cmd(&mut app.rt, '3');
    app
}

/// The popup's suggestions, top to bottom.
fn offered(rt: &Runtime<WindowShell>) -> Vec<String> {
    let tree = elements(rt);
    (0..).map_while(|at| tree.text_in(&format!("complete-{at}"), "label").map(str::to_owned)).collect()
}

fn key(rt: &mut Runtime<WindowShell>, k: Key) {
    press(rt, k, Mods::default());
}

fn clear(rt: &mut Runtime<WindowShell>) {
    rt.update(|s, _| s.session_mut().find.query.clear());
    rt.frame(0.0);
}

#[test]
fn each_operator_family_suggests_its_values_at_the_caret() {
    let mut app = inbox();
    let rt = &mut app.rt;
    let cases: [(&str, &[&str]); 8] = [
        ("ta", &["tag:"]),
        ("tag:", &["bug", "feature", "docs", LONG_TAG]),
        ("provider:", &["claude", "agy", "codex", "opencode"]),
        ("in:web", &["web-app"]),
        ("from:", &["user", "assistant"]),
        ("is:", &["bookmarked", "archived"]),
        ("has:", &["link"]),
        ("session:release", &["Release notes 0.9"]),
    ];
    for (typed, want) in cases {
        clear(rt);
        type_text(rt, typed);
        assert_eq!(offered(rt), want, "after {typed:?}");
        let ([fx, fy, _, fh], [px, py, ..]) = (rect(rt, "find-field"), rect(rt, "find-complete"));
        assert!(py >= fy + fh && px >= fx, "{typed:?}: the popup hangs under the field from the caret");
    }
    clear(rt);
    type_text(rt, "in:");
    let projects = offered(rt);
    assert!(["core", "docs-site", "web-app"].iter().all(|p| projects.iter().any(|o| o == p)), "every project: {projects:?}");
    clear(rt);
    type_text(rt, "flaky ");
    assert!(!elements(rt).has("find-complete"), "nothing between words");
}

#[test]
fn in_offers_workspaces_and_repos_by_name_and_never_a_folder_s_id() {
    let mut app = crate::registry::start(crate::registry::registry_seed());
    cmd(&mut app.rt, '3');
    let rt = &mut app.rt;
    for (typed, want) in [
        ("in:uuid", &["UUID Projects"][..]),
        ("in:claude", &["claude-manager"]),
        ("in:new", &["New workspace"]),
        ("in:rune-b", &["rune-bench"]),
        ("in:k", &["Checkout timeout", "New workspace", "Proj Backlog", "Proj KB Audit", "Shared Hooks", "kb", "workbench"]),
        ("in:019b", &[]),
    ] {
        clear(rt);
        type_text(rt, typed);
        assert_eq!(offered(rt), want, "after {typed:?}");
    }
}

#[test]
fn arrows_tab_and_return_take_a_suggestion_without_running_the_query() {
    let mut app = inbox();
    let rt = &mut app.rt;
    type_text(rt, "pro");
    key(rt, Key::Tab);
    assert_eq!(rt.state.session().find.query.text, "provider:", "Tab takes the operator, the caret on its value");
    assert_eq!(offered(rt), ["claude", "agy", "codex", "opencode"]);
    // Down past the last suggestion stays on it; Up steps back.
    for _ in 0..4 {
        key(rt, Key::Down);
    }
    key(rt, Key::Up);
    key(rt, Key::Up);
    key(rt, Key::Enter);
    assert_eq!(rt.state.session().find.query.text, "provider:agy ");
    assert_eq!(focused(rt).as_deref(), Some("find-field"));
    assert!(!elements(rt).has("find-complete"));
    type_text(rt, "tag:fe");
    click(rt, "complete-0");
    assert_eq!(rt.state.session().find.query.text, "provider:agy tag:feature ", "a click takes it too");
    assert_eq!(focused(rt).as_deref(), Some("find-field"), "and leaves the field focused");
    assert_eq!(rt.state.session().find.submitted(), None, "taking suggestions never ran the query");
    key(rt, Key::Enter);
    assert_eq!(rt.state.session().find.submitted(), Some("provider:agy tag:feature"), "Return with no popup runs it");
}

#[test]
fn escape_closes_the_popup_first_and_the_next_edit_brings_it_back() {
    let mut app = inbox();
    let rt = &mut app.rt;
    type_text(rt, "tag:");
    assert!(elements(rt).has("find-complete"));
    escape(rt);
    assert!(!elements(rt).has("find-complete"));
    assert_eq!(
        (rt.state.session().find.query.text.as_str(), focused(rt).as_deref()),
        ("tag:", Some("find-field")),
        "the query and focus stay"
    );
    type_text(rt, "bu");
    assert_eq!(offered(rt), ["bug"], "typing opens it again");
}

#[test]
fn the_calendar_browses_months_and_puts_the_picked_day_in_the_query() {
    let mut app = inbox();
    let rt = &mut app.rt;
    type_text(rt, "login before:");
    let Some(today) = rt.state.session().today() else { panic!("the backend's clock names a day") };
    let month = Month::of(today);
    let tree = elements(rt);
    assert!(tree.has("find-calendar") && !tree.has("find-complete"));
    assert_eq!(tree.text("cal-month"), Some(month.label().as_str()), "it opens on today's month");
    assert!(tree.has(&format!("cal-day:{}", today.iso())));
    click(rt, "cal-prev");
    assert_eq!(elements(rt).text("cal-month"), Some(month.prev().label().as_str()));
    assert_eq!(focused(rt).as_deref(), Some("find-field"), "browsing keeps the field focused");
    click(rt, "cal-next");
    click(rt, "cal-next");
    assert_eq!(elements(rt).text("cal-month"), Some(month.next().label().as_str()));
    click(rt, "cal-today");
    assert_eq!(elements(rt).text("cal-month"), Some(month.label().as_str()));
    let first = Day { year: month.year, month: month.month, day: 1 };
    click(rt, &format!("cal-day:{}", first.iso()));
    assert_eq!(rt.state.session().find.query.text, format!("login before:{} ", first.iso()));
    assert!(!elements(rt).has("find-calendar"), "the value is done");

    type_text(rt, "after:2025-02-10");
    assert_eq!(elements(rt).text("cal-month"), Some("Feb 2025"), "a typed date opens its month");
}
