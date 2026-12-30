//! The find field beyond its popup's basics: Return over a bare word's operator list searches (only a value list or a
//! moved highlight takes a suggestion), the ✕ clears the query, its hits and a page in flight, `tool:` suggests the
//! tools the sessions called, the MiniCalendar's optional time goes into a picked day, and a card says how often its
//! message holds the term.

use ccm_domain::backend::find::FindPage;
use ccm_ui::WindowShell;
use ccm_ui::state::WindowEvent;
use rune::{Key, Mods, Runtime};

use crate::support::{TALL, TestApp, click, cmd, elements, focused, press, type_text};

fn inbox() -> TestApp {
    let mut app = crate::support::inbox().size(TALL).start();
    cmd(&mut app.rt, '3');
    app
}

fn key(rt: &mut Runtime<WindowShell>, k: Key) {
    press(rt, k, Mods::default());
}

#[test]
fn return_searches_a_last_word_that_only_looks_like_an_operator() {
    let mut app = inbox();
    let rt = &mut app.rt;
    for (typed, word) in [("how to", "to"), ("error in", "in"), ("fix the session", "session")] {
        rt.update(|s, _| s.session_mut().find.query.clear());
        type_text(rt, typed);
        assert!(elements(rt).has("find-complete"), "{word:?} offers its operator");
        key(rt, Key::Enter);
        assert_eq!(rt.state.session().find.query.text, typed, "Return leaves the query as typed");
        assert_eq!(rt.state.session().find.submitted(), Some(typed), "and runs it");
    }
    rt.update(|s, _| s.session_mut().find.query.clear());
    type_text(rt, "how to");
    key(rt, Key::Down);
    key(rt, Key::Up);
    key(rt, Key::Enter);
    assert_eq!(rt.state.session().find.query.text, "how tool:", "a highlight the arrows moved is taken");
    assert_eq!(rt.state.session().find.submitted(), Some("fix the session"), "and nothing ran");
}

#[test]
fn the_clear_button_empties_the_query_its_hits_and_a_page_in_flight() {
    let mut app = inbox();
    assert!(!elements(&app.rt).has("find-clear"), "no ✕ on an empty field");
    type_text(&mut app.rt, "the");
    key(&mut app.rt, Key::Enter);
    app.pump_until("the hits", |rt| !rt.state.session().find.hits().is_empty());
    let rt = &mut app.rt;
    rt.update(|s, _| s.session_mut().load_more());
    click(rt, "find-clear");
    let tree = elements(rt);
    assert_eq!(rt.state.session().find.query.text, "");
    assert!(
        rt.state.session().find.hits().is_empty()
            && rt.state.session().find.submitted().is_none()
            && rt.state.session().find.pending().is_none()
    );
    assert!(!tree.has("find-count") && !tree.has("find-clear") && tree.has("find-legend"), "back to the empty field's legend");
    assert_eq!(focused(rt).as_deref(), Some("find-field"), "the field keeps focus");
    let key = rt.state.key().clone();
    let late = FindPage { query: "the".into(), page: 1, hits: Vec::new(), truncated: false };
    rt.state.shared().deliver(&key, WindowEvent::FindResults(late));
    rt.frame(0.0);
    assert!(rt.state.session().find.submitted().is_none() && elements(rt).text("find-count").is_none(), "a late page is dropped");
}

#[test]
fn tool_suggests_the_tools_the_sessions_called_most_used_first() {
    let mut app = inbox();
    let rt = &mut app.rt;
    let tools: Vec<String> = rt.state.session().data().tools.iter().map(|(name, _)| name.clone()).collect();
    assert!(!tools.is_empty(), "the list came with its tools");
    type_text(rt, "tool:");
    let tree = elements(rt);
    let offered: Vec<&str> = (0..).map_while(|at| tree.text_in(&format!("complete-{at}"), "label")).collect();
    let most_used: Vec<&str> = tools.iter().take(offered.len()).map(String::as_str).collect();
    assert_eq!(offered, most_used);
    let some = &tools[0];
    let part = &some[1..some.len().min(3)];
    rt.update(|s, _| s.session_mut().find.query.clear());
    type_text(rt, &format!("tool:{}", part.to_uppercase()));
    assert!(elements(rt).texts_under("find-complete").contains(&some.as_str()), "matched anywhere in the name, any case");
}

#[test]
fn the_calendar_puts_its_time_with_the_picked_day() {
    let mut app = inbox();
    let rt = &mut app.rt;
    type_text(rt, "cookie after:2025-02-01");
    click(rt, "cal-time");
    type_text(rt, "9:30");
    assert!(elements(rt).has("find-calendar"), "the calendar stays up while its time field has focus");
    click(rt, "cal-day:2025-02-10");
    assert_eq!(rt.state.session().find.query.text, "cookie after:2025-02-10T09:30 ");
    assert_eq!(focused(rt).as_deref(), Some("find-field"), "the find field takes focus back");

    type_text(rt, "before:2025-03-04T18:15");
    click(rt, "cal-day:2025-03-05");
    assert_eq!(rt.state.session().find.query.text, "cookie after:2025-02-10T09:30 before:2025-03-05T18:15 ", "a typed time is kept");

    type_text(rt, "before:2025-04-01");
    click(rt, "cal-time");
    type_text(rt, "07:05");
    key(rt, Key::Enter);
    assert!(rt.state.session().find.query.text.ends_with("before:2025-04-01T07:05 "), "Return takes the typed day at the time");
}

#[test]
fn a_card_counts_the_terms_occurrences_and_fills_each_one() {
    let mut app = inbox();
    type_text(&mut app.rt, "the");
    key(&mut app.rt, Key::Enter);
    app.pump_until("the hits", |rt| !rt.state.session().find.hits().is_empty());
    let hits = app.rt.state.session().find.hits().to_vec();
    let Some(at) = hits.iter().position(|h| h.match_count > 1) else { panic!("a message holds `the` more than once: {hits:?}") };
    let tree = elements(&app.rt);
    let count = hits[at].match_count;
    assert_eq!(tree.text_in(&format!("hit:{at}"), "occurrences"), Some(format!("×{count}").as_str()));
    assert_eq!(hits[at].ranges.len(), count as usize, "every match in the snippet is filled: {:?}", hits[at]);
    let Some(once) = hits.iter().position(|h| h.match_count == 1) else { panic!("a message says it once: {hits:?}") };
    assert_eq!(tree.text_in(&format!("hit:{once}"), "occurrences"), None, "no badge for one");
}
