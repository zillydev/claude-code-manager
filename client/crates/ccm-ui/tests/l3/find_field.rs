//! The find field beyond its popup's basics: Return over a bare word's operator list searches (only a value list or a
//! moved highlight takes a suggestion), the ✕ clears the query, its hits and a page in flight, `tool:` suggests the
//! tools the sessions called, the MiniCalendar's optional time goes into a picked day, and a card says how often its
//! message holds the term.

use std::sync::Arc;

use ccm_core::{Command, FakeBackend};
use ccm_domain::backend::find::FindPage;
use ccm_ui::State;
use ccm_ui::state::WindowEvent;
use rune::{Key, Mods, Runtime};

use ccm_domain::backend::transcript::TurnKind;

use crate::support::{TALL, click, cmd, data, elements, focused, press, runtime_with, sent, type_text};

fn inbox() -> (Arc<FakeBackend>, Runtime<State>) {
    let backend = Arc::new(FakeBackend::scenario("inbox").unwrap_or_else(|| panic!("inbox")));
    let mut rt = runtime_with(Arc::clone(&backend), TALL, true);
    cmd(&mut rt, '3');
    (backend, rt)
}

fn finds(backend: &FakeBackend) -> Vec<String> {
    sent(backend, |c| if let Command::GlobalFind { query, .. } = c { Some(query) } else { None })
}

fn key(rt: &mut Runtime<State>, k: Key) {
    press(rt, k, Mods::default());
}

#[test]
fn return_searches_a_last_word_that_only_looks_like_an_operator() {
    let (backend, mut rt) = inbox();
    for (typed, word) in [("how to", "to"), ("error in", "in"), ("fix the session", "session")] {
        rt.update(|s, _| s.find.query.clear());
        type_text(&mut rt, typed);
        assert!(elements(&rt).has("find-complete"), "{word:?} offers its operator");
        key(&mut rt, Key::Enter);
        assert_eq!(rt.state.find.query.text, typed, "Return leaves the query as typed");
        assert_eq!(finds(&backend).last().map(String::as_str), Some(typed), "and runs it");
    }
    rt.update(|s, _| s.find.query.clear());
    type_text(&mut rt, "how to");
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Up);
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.find.query.text, "how tool:", "a highlight the arrows moved is taken");
    assert_eq!(finds(&backend).len(), 3);
}

#[test]
fn the_clear_button_empties_the_query_its_hits_and_a_page_in_flight() {
    let (backend, mut rt) = inbox();
    assert!(!elements(&rt).has("find-clear"), "no ✕ on an empty field");
    type_text(&mut rt, "the");
    key(&mut rt, Key::Enter);
    rt.frame(0.0);
    assert!(!rt.state.find.hits().is_empty());
    rt.update(|s, _| s.load_more());
    click(&mut rt, "find-clear");
    let tree = elements(&rt);
    assert_eq!(rt.state.find.query.text, "");
    assert!(rt.state.find.hits().is_empty() && rt.state.find.submitted().is_none() && rt.state.find.pending().is_none());
    assert!(!tree.has("find-count") && !tree.has("find-clear") && tree.has("find-legend"), "back to the empty field's legend");
    assert_eq!(focused(&rt).as_deref(), Some("find-field"), "the field keeps focus");
    let key = rt.state.key().clone();
    let late = FindPage { query: "the".into(), page: 1, hits: Vec::new(), truncated: false };
    rt.state.shared().deliver(&key, WindowEvent::FindResults(late));
    rt.frame(0.0);
    assert!(rt.state.find.submitted().is_none() && elements(&rt).text("find-count").is_none(), "a late page is dropped");
    assert_eq!(finds(&backend).len(), 1 + usize::from(rt.state.find.truncated()), "nothing more was asked");
}

#[test]
fn tool_suggests_the_tools_the_sessions_called_most_used_first() {
    let (_backend, mut rt) = inbox();
    let tools: Vec<String> = rt.state.data().tools.iter().map(|(name, _)| name.clone()).collect();
    assert!(!tools.is_empty(), "the list came with its tools");
    type_text(&mut rt, "tool:");
    let tree = elements(&rt);
    let offered: Vec<&str> = (0..).map_while(|at| tree.text_in(&format!("complete-{at}"), "label")).collect();
    let most_used: Vec<&str> = tools.iter().take(offered.len()).map(String::as_str).collect();
    assert_eq!(offered, most_used);
    let some = &tools[0];
    let part = &some[1..some.len().min(3)];
    rt.update(|s, _| s.find.query.clear());
    type_text(&mut rt, &format!("tool:{}", part.to_uppercase()));
    assert!(elements(&rt).texts_under("find-complete").contains(&some.as_str()), "matched anywhere in the name, any case");
}

#[test]
fn the_calendar_puts_its_time_with_the_picked_day() {
    let (_backend, mut rt) = inbox();
    type_text(&mut rt, "cookie after:2025-02-01");
    click(&mut rt, "cal-time");
    type_text(&mut rt, "9:30");
    assert!(elements(&rt).has("find-calendar"), "the calendar stays up while its time field has focus");
    click(&mut rt, "cal-day:2025-02-10");
    assert_eq!(rt.state.find.query.text, "cookie after:2025-02-10T09:30 ");
    assert_eq!(focused(&rt).as_deref(), Some("find-field"), "the find field takes focus back");

    type_text(&mut rt, "before:2025-03-04T18:15");
    click(&mut rt, "cal-day:2025-03-05");
    assert_eq!(rt.state.find.query.text, "cookie after:2025-02-10T09:30 before:2025-03-05T18:15 ", "a typed time is kept");

    type_text(&mut rt, "before:2025-04-01");
    click(&mut rt, "cal-time");
    type_text(&mut rt, "07:05");
    key(&mut rt, Key::Enter);
    assert!(rt.state.find.query.text.ends_with("before:2025-04-01T07:05 "), "Return takes the typed day at the time");
}

#[test]
fn a_card_counts_the_terms_occurrences_and_fills_each_one() {
    let mut d = data("inbox");
    let first = d.transcripts.values_mut().flat_map(|t| t.turns.iter_mut()).find_map(|turn| match &mut turn.kind {
        TurnKind::User { text, .. } => Some(text),
        _ => None,
    });
    let Some(text) = first else { panic!("inbox has a prompt") };
    *text = "The cookie races: the cookie expires, then the cookie is gone.".into();
    let backend = Arc::new(FakeBackend::from_data(d));
    let mut rt = runtime_with(Arc::clone(&backend), TALL, true);
    cmd(&mut rt, '3');
    type_text(&mut rt, "cookie");
    key(&mut rt, Key::Enter);
    rt.frame(0.0);
    let hits = rt.state.find.hits().to_vec();
    let Some(at) = hits.iter().position(|h| h.match_count == 3) else { panic!("the prompt holds `cookie` three times: {hits:?}") };
    let tree = elements(&rt);
    assert_eq!(tree.text_in(&format!("hit:{at}"), "occurrences"), Some("×3"));
    assert_eq!(hits[at].ranges.len(), 3, "every match in the snippet is filled: {:?}", hits[at]);
    let Some(once) = hits.iter().position(|h| h.match_count == 1) else { panic!("a reply says it once: {hits:?}") };
    assert_eq!(tree.text_in(&format!("hit:{once}"), "occurrences"), None, "no badge for one");
}
