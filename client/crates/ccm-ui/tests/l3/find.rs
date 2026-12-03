//! Global find (⌘3, ⇧⌘F) through the real input paths: Return runs the query and its hits draw under their sessions
//! with the match filled, Load more appends the next page, a query with bad operators shows its errors and sends
//! nothing, the legend shows between words while the field has focus and until a query runs, a hit's click opens its
//! session with the pane staying, and ⇧⌘F takes the keys typed in the same frame.

use std::sync::Arc;

use ccm_core::{Command, FakeBackend};
use ccm_ui::State;
use ccm_ui::state::{ResultRow, Tab, WindowEvent};
use rune::{Key, KeyEvent, Mods, Runtime};

use crate::support::{
    CMD, TALL, click, cmd, elements, focused, frames, paints, press, runtime_with, second_window, sent, settle, type_text,
};

fn scenario(name: &str) -> (Arc<FakeBackend>, Runtime<State>) {
    let backend = Arc::new(FakeBackend::scenario(name).unwrap_or_else(|| panic!("{name}")));
    let rt = runtime_with(Arc::clone(&backend), TALL, true);
    (backend, rt)
}

/// Every `GlobalFind` sent, as (query, page).
fn finds(backend: &FakeBackend) -> Vec<(String, u32)> {
    sent(backend, |c| if let Command::GlobalFind { query, page } = c { Some((query, page)) } else { None })
}

/// ⌘3, `query` typed, Return, and a frame for the answer.
fn search(rt: &mut Runtime<State>, query: &str) {
    cmd(rt, '3');
    type_text(rt, query);
    press(rt, Key::Enter, Mods::default());
    rt.frame(0.0);
}

#[test]
fn return_runs_the_query_and_hits_draw_under_their_sessions_with_the_match_filled() {
    let (backend, mut rt) = scenario("inbox");
    search(&mut rt, "the");
    assert_eq!(finds(&backend), [("the".to_owned(), 0)]);
    let hits = rt.state.find.hits().to_vec();
    assert!(hits.len() > 2, "{hits:?}");
    let tree = elements(&rt);
    assert_eq!(tree.text("find-count"), Some(format!("{} results", hits.len()).as_str()));
    let headers: Vec<usize> =
        rt.state.find.rows().iter().filter_map(|r| if let ResultRow::Session(at) = r { Some(*at) } else { None }).collect();
    assert_eq!(headers[0], 0, "the first hit opens with its session's header");
    assert!(
        headers.windows(2).all(|w| hits[w[0]].session != hits[w[1]].session) && headers.len() > 1,
        "a header where the session changes"
    );
    let first = &hits[0];
    let row = rt.state.data().row(&first.session).cloned().unwrap_or_else(|| panic!("{} is listed", first.session));
    assert_eq!(tree.text_in("hit-session:0", "name"), Some(row.title.as_str()));
    assert_eq!(tree.text_in("hit-session:0", "project"), Some(row.project.as_str()));
    assert_eq!(tree.label_in("hit-session:0", "provider"), Some(row.provider.as_str()));
    assert_eq!(tree.text_in("hit:0", "snippet"), Some(first.snippet.as_str()));
    assert!(!first.ranges.is_empty(), "{first:?}");
    for &(from, to) in &first.ranges {
        assert!(first.snippet[from as usize..to as usize].eq_ignore_ascii_case("the"), "each range is a match: {first:?}");
    }
    settle(&mut rt);
    assert!(paints(&rt, ccm_ui::tokens::palette(true).match_bg), "the match is filled");
    assert!(!tree.has("find-load-more"), "one page holds them all");
}

#[test]
fn load_more_appends_the_next_page() {
    let (backend, mut rt) = scenario("long-session");
    search(&mut rt, "migration");
    let page0 = rt.state.find.hits().to_vec();
    assert_eq!(page0.len(), ccm_core::store::FIND_PAGE);
    assert_eq!(elements(&rt).text("find-count"), Some("200+ results"));
    click(&mut rt, "find-load-more");
    rt.frame(0.0);
    assert_eq!(finds(&backend), [("migration".to_owned(), 0), ("migration".to_owned(), 1)]);
    let both = rt.state.find.hits();
    assert_eq!(both.len(), 2 * ccm_core::store::FIND_PAGE);
    assert_eq!(both[..page0.len()], page0[..], "page 0 stays, page 1 follows it");
    assert_ne!(both[page0.len()].message_uuid, page0[0].message_uuid);
    assert_eq!(elements(&rt).text("find-count"), Some("400+ results"));
    assert_eq!(rt.state.find.rows().iter().filter(|r| matches!(r, ResultRow::Session(_))).count(), 1, "one session, one header");
}

#[test]
fn a_query_with_bad_operators_shows_its_errors_and_sends_nothing() {
    let (backend, mut rt) = scenario("inbox");
    search(&mut rt, "login before:2026-13-01 from:bot");
    assert!(finds(&backend).is_empty(), "a refused query never runs");
    let tree = elements(&rt);
    assert_eq!(tree.text("find-error-0"), Some("before: expects yyyy-mm-dd or yyyy-mm-ddThh:mm, got \"2026-13-01\""));
    assert_eq!(tree.text("find-error-1"), Some("from: expects user|assistant, got \"bot\""));
    assert!(!tree.has("find-count"));
    for _ in 0.."login before:2026-13-01 from:bot".len() {
        press(&mut rt, Key::Backspace, Mods::default());
    }
    type_text(&mut rt, "login after:2026-01-01");
    press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(finds(&backend), [("login after:2026-01-01".to_owned(), 0)]);
    assert!(!elements(&rt).has("find-errors"), "a query that runs clears them");
}

#[test]
fn the_legend_shows_between_words_while_the_field_has_focus_and_adds_an_operator() {
    let (_backend, mut rt) = scenario("inbox");
    cmd(&mut rt, '3');
    assert!(elements(&rt).has("find-legend"), "the focused empty field explains the operators");
    type_text(&mut rt, "cache");
    assert!(!elements(&rt).has("find-legend"), "mid-word the popup at the caret has the say");
    type_text(&mut rt, " ");
    assert!(elements(&rt).has("find-legend"), "between words it offers the next operator");
    click(&mut rt, "legend:tag");
    assert_eq!(rt.state.find.query.text, "cache tag:");
    assert_eq!(focused(&rt).as_deref(), Some("find-field"), "the legend leaves the field focused");
    assert!(elements(&rt).has("find-complete"), "the new operator offers its values");
    press(&mut rt, Key::Backspace, Mods::default());
    press(&mut rt, Key::Backspace, Mods::default());
    press(&mut rt, Key::Backspace, Mods::default());
    press(&mut rt, Key::Backspace, Mods::default());
    assert_eq!(rt.state.find.query.text, "cache ");
    press(&mut rt, Key::Enter, Mods::default());
    rt.frame(0.0);
    assert!(!elements(&rt).has("find-legend"), "a query run gives the results the room");
    type_text(&mut rt, " ");
    assert!(elements(&rt).has("find-legend"), "typing again brings it back");
    click(&mut rt, "empty-state");
    assert_ne!(focused(&rt).as_deref(), Some("find-field"));
    assert!(!elements(&rt).has("find-legend"), "an unfocused field shows none");
}

#[test]
fn a_hit_opens_its_session_here_and_the_pane_stays() {
    let (_backend, mut rt) = scenario("inbox");
    search(&mut rt, "cookie");
    let Some(hit) = rt.state.find.hits().first().cloned() else { panic!("a hit for cookie") };
    click(&mut rt, "hit:0");
    assert_eq!(rt.state.active_id(), Some(&hit.session));
    assert_eq!(rt.state.scroll_target(), Some((&hit.session, hit.message_uuid.as_str())));
    assert_eq!(rt.state.sidebar.tab, Tab::Find);
    assert!(elements(&rt).has("pane-find") && elements(&rt).has("session-header"));
    assert_eq!(rt.state.find.hits().len(), 1, "the results stay");
}

#[test]
fn shift_cmd_f_focuses_the_field_and_takes_keys_typed_in_the_same_frame() {
    for from_field in [false, true] {
        let (_backend, mut rt) = scenario("idle");
        if from_field {
            click(&mut rt, "session-filter");
        }
        rt.key(KeyEvent { key: Key::Command('f'), mods: Mods { shift: true, ..CMD } });
        rt.key(KeyEvent { key: Key::Text("flaky".into()), mods: Mods::default() });
        rt.frame(0.0);
        assert_eq!(rt.state.sidebar.tab, Tab::Find);
        assert_eq!(rt.state.find.query.text, "flaky", "typed with focus in the session filter: {from_field}");
        assert_eq!(rt.state.filters.text.text, "", "nothing reached the session filter");
        assert_eq!(focused(&rt).as_deref(), Some("find-field"));
    }
}

#[test]
fn each_window_hears_the_answer_to_its_own_find() {
    let (_backend, mut first) = scenario("inbox");
    let (_key, mut second) = second_window(&first, None);
    cmd(&mut first, '3');
    type_text(&mut first, "cookie");
    cmd(&mut second, '3');
    type_text(&mut second, "eight modules");
    press(&mut first, Key::Enter, Mods::default());
    press(&mut second, Key::Enter, Mods::default());
    frames(&mut [&mut first, &mut second]);
    frames(&mut [&mut first, &mut second]);
    let snippets = |rt: &Runtime<State>| rt.state.find.hits().iter().map(|h| h.snippet.clone()).collect::<Vec<_>>();
    assert_eq!(snippets(&first), ["It races the session cookie."]);
    assert_eq!(snippets(&second), ["Split into eight modules."]);
}

#[test]
fn a_refusal_from_the_backend_shows_under_the_field() {
    let (_backend, mut rt) = scenario("inbox");
    cmd(&mut rt, '3');
    let key = rt.state.key().clone();
    rt.state.shared().deliver(&key, WindowEvent::FindRefused(vec!["tag: reading the tags failed".into()]));
    rt.frame(0.0);
    assert_eq!(elements(&rt).text("find-error-0"), Some("tag: reading the tags failed"));
}

#[test]
fn pills_say_how_the_query_parses_and_a_card_names_its_role_and_moment() {
    let (_backend, mut rt) = scenario("inbox");
    cmd(&mut rt, '3');
    type_text(&mut rt, "cookie from:assistant ");
    assert_eq!(elements(&rt).texts_under("find-pills"), ["from: assistant", "\"cookie\"", "⏎ to search"]);
    type_text(&mut rt, "tag:");
    assert!(elements(&rt).has("find-complete") && !elements(&rt).has("find-pills"), "suggestions take the pills' place");
    click(&mut rt, "find-clear");
    type_text(&mut rt, "cookie");
    press(&mut rt, Key::Enter, Mods::default());
    rt.frame(0.0);
    let Some(hit) = rt.state.find.hits().first().cloned() else { panic!("a hit for cookie") };
    let tree = elements(&rt);
    assert_eq!(tree.text_in("hit:0", "role"), Some(hit.role.as_str()));
    let when = tree.text_in("hit:0", "time").unwrap_or_default();
    assert!(when.starts_with("· ") && (when.ends_with(" AM") || when.ends_with(" PM")), "{when:?}");
    assert!(tree.has("find-pills"), "the pills stay over the results");
}
