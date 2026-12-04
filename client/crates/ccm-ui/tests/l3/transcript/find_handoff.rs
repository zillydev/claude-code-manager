//! A global-find hit opens its session's find bar on the query's free text, the active match the first in the hit's
//! turn; and a search with nothing new (an edit typed and taken back, ⌘F on an open bar) keeps the active match.

use rune::{Key, Mods, Runtime};

use super::find::{alphas, count, find};
use super::{first_idle, idle_with, opened};
use crate::support::{click, cmd, focused, press, runtime_with, settle, type_text};
use ccm_core::FakeBackend;
use ccm_ui::State;
use ccm_ui::views::transcript::find_bar::FIELD;

/// The Find tab's field on `query`, run.
fn global(rt: &mut Runtime<State>, query: &str) {
    cmd(rt, '3');
    type_text(rt, query);
    press(rt, Key::Enter, Mods::default());
    settle(rt);
}

#[test]
fn a_global_find_hit_opens_the_bar_on_its_term_at_the_hits_turn() {
    let backend = std::sync::Arc::new(FakeBackend::from_data(idle_with(alphas())));
    let mut rt = runtime_with(backend, ccm_ui::tokens::WINDOW, true);
    global(&mut rt, "from:assistant alpha");
    let hits = rt.state.find.hits().to_vec();
    let Some(at) = hits.iter().position(|h| h.message_uuid == "a1") else { panic!("a hit in a1: {hits:?}") };
    click(&mut rt, &format!("hit:{at}"));
    settle(&mut rt);
    assert_eq!(rt.state.active_id().map(|s| s.as_str()), Some(first_idle()));
    let bar = &rt.state.find_bar;
    assert!(bar.is_open(), "the bar opened with the transcript");
    assert_eq!(bar.query.text, "alpha", "the query's free text, its operators left out");
    assert_eq!(focused(&rt).as_deref(), Some(FIELD));
    // u1's match is first; a1's two follow, and the hit's turn starts at its first.
    assert_eq!(count(&rt), (2, 4));
    let active = rt.state.transcript_view().search().active_hit().map(|h| h.turn);
    assert_eq!(active, Some(1), "on the hit's turn");
}

#[test]
fn a_hit_in_the_open_session_opens_the_bar_there_too_and_escapes_a_regex() {
    let (_b, mut rt) = opened(idle_with(alphas()), first_idle(), ccm_ui::tokens::WINDOW);
    rt.update(|s, _| s.find_toggle(ccm_ui::state::Toggle::Regex));
    rt.update(|s, tx| {
        s.close_find(tx);
    });
    global(&mut rt, "alpha.");
    let hits = rt.state.find.hits().to_vec();
    let Some(at) = hits.iter().position(|h| h.message_uuid == "u3") else { panic!("a hit in u3: {hits:?}") };
    click(&mut rt, &format!("hit:{at}"));
    settle(&mut rt);
    assert_eq!(rt.state.find_bar.query.text, r"alpha\.", "a literal term under the regex toggle");
    assert_eq!(count(&rt), (2, 2), "a1 and u3 hold `alpha.`, and the hit is u3");
}

#[test]
fn a_search_with_nothing_new_keeps_the_active_match() {
    let (_b, mut rt) = opened(idle_with(alphas()), first_idle(), ccm_ui::tokens::WINDOW);
    find(&mut rt, "alpha");
    press(&mut rt, Key::Enter, Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert_eq!(count(&rt), (3, 4));
    type_text(&mut rt, "x");
    press(&mut rt, Key::Backspace, Mods::default());
    super::find::pause(&mut rt);
    assert_eq!(count(&rt), (3, 4), "an edit taken back searches nothing new");
    cmd(&mut rt, 'f');
    settle(&mut rt);
    assert_eq!(count(&rt), (3, 4), "⌘F on the open bar keeps it");
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert_eq!(count(&rt), (4, 4), "and Enter still steps");
}
