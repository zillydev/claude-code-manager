//! The find field's popup at its caret on the `inbox` scenario: operators, then each operator family's values from
//! what the app knows, taken with ↑/↓, Tab and Return or a click; Escape closes it before anything else; and the
//! MiniCalendar for `before:`/`after:`, browsed by month, whose day goes into the query.

use std::sync::Arc;

use ccm_core::{Command, FakeBackend};
use ccm_ui::State;
use ccm_ui::search::calendar::{Day, Month};
use rune::{Key, Mods, Runtime};

use crate::support::{TALL, click, cmd, elements, escape, focused, press, rect, runtime_with, sent, type_text};

fn inbox() -> (Arc<FakeBackend>, Runtime<State>) {
    let backend = Arc::new(FakeBackend::scenario("inbox").unwrap_or_else(|| panic!("inbox")));
    let mut rt = runtime_with(Arc::clone(&backend), TALL, true);
    cmd(&mut rt, '3');
    (backend, rt)
}

/// The popup's suggestions, top to bottom.
fn offered(rt: &Runtime<State>) -> Vec<String> {
    let tree = elements(rt);
    (0..).map_while(|at| tree.text_in(&format!("complete-{at}"), "label").map(str::to_owned)).collect()
}

fn key(rt: &mut Runtime<State>, k: Key) {
    press(rt, k, Mods::default());
}

fn clear(rt: &mut Runtime<State>) {
    rt.update(|s, _| s.find.query.clear());
    rt.frame(0.0);
}

#[test]
fn each_operator_family_suggests_its_values_at_the_caret() {
    let (_backend, mut rt) = inbox();
    let cases: [(&str, &[&str]); 9] = [
        ("ta", &["tag:"]),
        ("tag:", &["bug", "feature", "docs", "needs-a-long-investigation-before-the-release"]),
        ("provider:", &["claude", "agy"]),
        ("in:", &["core", "docs-site", "web-app"]),
        ("in:web", &["web-app"]),
        ("from:", &["user", "assistant"]),
        ("is:", &["bookmarked"]),
        ("has:", &["link"]),
        ("session:flaky", &["Fix the flaky login test"]),
    ];
    for (typed, want) in cases {
        clear(&mut rt);
        type_text(&mut rt, typed);
        assert_eq!(offered(&rt), want, "after {typed:?}");
        let ([fx, fy, _, fh], [px, py, ..]) = (rect(&rt, "find-field"), rect(&rt, "find-complete"));
        assert!(py >= fy + fh && px >= fx, "{typed:?}: the popup hangs under the field from the caret");
    }
    clear(&mut rt);
    type_text(&mut rt, "flaky ");
    assert!(!elements(&rt).has("find-complete"), "nothing between words");
}

#[test]
fn arrows_tab_and_return_take_a_suggestion_without_running_the_query() {
    let (backend, mut rt) = inbox();
    type_text(&mut rt, "pro");
    key(&mut rt, Key::Tab);
    assert_eq!(rt.state.find.query.text, "provider:", "Tab takes the operator, the caret on its value");
    assert_eq!(offered(&rt), ["claude", "agy"]);
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Up);
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.find.query.text, "provider:agy ");
    assert_eq!(focused(&rt).as_deref(), Some("find-field"));
    assert!(!elements(&rt).has("find-complete"));
    type_text(&mut rt, "tag:fe");
    click(&mut rt, "complete-0");
    assert_eq!(rt.state.find.query.text, "provider:agy tag:feature ", "a click takes it too");
    assert_eq!(focused(&rt).as_deref(), Some("find-field"), "and leaves the field focused");
    let finds = sent(&backend, |c| matches!(c, Command::GlobalFind { .. }).then_some(()));
    assert!(finds.is_empty(), "taking suggestions never ran the query");
    key(&mut rt, Key::Enter);
    assert_eq!(sent(&backend, |c| matches!(c, Command::GlobalFind { .. }).then_some(())).len(), 1, "Return with no popup runs it");
}

#[test]
fn escape_closes_the_popup_first_and_the_next_edit_brings_it_back() {
    let (_backend, mut rt) = inbox();
    type_text(&mut rt, "tag:");
    assert!(elements(&rt).has("find-complete"));
    escape(&mut rt);
    assert!(!elements(&rt).has("find-complete"));
    assert_eq!((rt.state.find.query.text.as_str(), focused(&rt).as_deref()), ("tag:", Some("find-field")), "the query and focus stay");
    type_text(&mut rt, "bu");
    assert_eq!(offered(&rt), ["bug"], "typing opens it again");
}

#[test]
fn the_calendar_browses_months_and_puts_the_picked_day_in_the_query() {
    let (_backend, mut rt) = inbox();
    type_text(&mut rt, "login before:");
    let Some(today) = rt.state.today() else { panic!("the fake's clock names a day") };
    let month = Month::of(today);
    let tree = elements(&rt);
    assert!(tree.has("find-calendar") && !tree.has("find-complete"));
    assert_eq!(tree.text("cal-month"), Some(month.label().as_str()), "it opens on today's month");
    assert!(tree.has(&format!("cal-day:{}", today.iso())));
    click(&mut rt, "cal-prev");
    assert_eq!(elements(&rt).text("cal-month"), Some(month.prev().label().as_str()));
    assert_eq!(focused(&rt).as_deref(), Some("find-field"), "browsing keeps the field focused");
    click(&mut rt, "cal-next");
    click(&mut rt, "cal-next");
    assert_eq!(elements(&rt).text("cal-month"), Some(month.next().label().as_str()));
    click(&mut rt, "cal-today");
    assert_eq!(elements(&rt).text("cal-month"), Some(month.label().as_str()));
    let first = Day { year: month.year, month: month.month, day: 1 };
    click(&mut rt, &format!("cal-day:{}", first.iso()));
    assert_eq!(rt.state.find.query.text, format!("login before:{} ", first.iso()));
    assert!(!elements(&rt).has("find-calendar"), "the value is done");

    type_text(&mut rt, "after:2025-02-10");
    assert_eq!(elements(&rt).text("cal-month"), Some("Feb 2025"), "a typed date opens its month");
}
