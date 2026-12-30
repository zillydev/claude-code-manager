//! A global-find hit opens its session's find bar on the query's free text, the active match the first in the hit's
//! turn; and a search with nothing new (an edit typed and taken back, ⌘F on an open bar) keeps the active match.

use rune::{Key, Mods};

use super::find::{ALPHAS, alphas, count, find, window};
use crate::support::{click, cmd, focused, press, prompt, reply, settle, type_text};
use ccm_ui::views::transcript::find_bar::FIELD;

#[test]
fn a_global_find_hit_opens_the_bar_on_its_term_at_the_hits_turn() {
    let mut app = crate::support::Seed::new().size(crate::support::TALL).start();
    let (id, a1) = (app.id(alphas()).to_owned(), reply(alphas(), 0));
    cmd(&mut app.rt, '3');
    type_text(&mut app.rt, "from:assistant alpha");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the hits", |rt| rt.state.session().find.hits().iter().any(|h| h.message_uuid == a1));
    let rt = &mut app.rt;
    let hits = rt.state.session().find.hits().to_vec();
    let Some(at) = hits.iter().position(|h| h.message_uuid == a1) else { panic!("a hit in the first reply: {hits:?}") };
    click(rt, &format!("hit:{at}"));
    app.pump_until("the session's transcript", |rt| {
        rt.state.session().active_id().is_some_and(|s| s.as_str() == id) && !rt.state.session().transcript_view().turns().is_empty()
    });
    let rt = &mut app.rt;
    settle(rt);
    let bar = &rt.state.session().find_bar;
    assert!(bar.is_open(), "the bar opened with the transcript");
    assert_eq!(bar.query.text, "alpha", "the query's free text, its operators left out");
    assert_eq!(focused(rt).as_deref(), Some(FIELD));
    // The first prompt's three matches come first; the reply's two follow, and the hit's turn starts at its first.
    assert_eq!(count(rt), (4, ALPHAS));
    let active = rt.state.session().transcript_view().search().active_hit().map(|h| h.turn);
    assert_eq!(active, Some(1), "on the hit's turn");
}

#[test]
fn a_hit_in_the_open_session_opens_the_bar_there_too_and_escapes_a_regex() {
    let mut app = window(alphas());
    let u3 = prompt(alphas(), 2);
    app.rt.update(|s, _| s.session_mut().find_toggle(ccm_ui::state::Toggle::Regex));
    app.rt.update(|s, tx| {
        let s = s.session_mut();
        s.close_find(tx);
    });
    cmd(&mut app.rt, '3');
    type_text(&mut app.rt, "alpha.");
    press(&mut app.rt, Key::Enter, Mods::default());
    app.pump_until("the hits", |rt| rt.state.session().find.hits().iter().any(|h| h.message_uuid == u3));
    let rt = &mut app.rt;
    let hits = rt.state.session().find.hits().to_vec();
    let Some(at) = hits.iter().position(|h| h.message_uuid == u3) else { panic!("a hit in the third prompt: {hits:?}") };
    click(rt, &format!("hit:{at}"));
    settle(rt);
    assert_eq!(rt.state.session().find_bar.query.text, r"alpha\.", "a literal term under the regex toggle");
    assert_eq!(count(rt), (3, 3), "the first prompt, its reply and the third prompt hold `alpha.`, and the hit is the third prompt");
}

#[test]
fn a_search_with_nothing_new_keeps_the_active_match() {
    let mut app = window(alphas());
    let rt = &mut app.rt;
    find(rt, "alpha");
    press(rt, Key::Enter, Mods::default());
    press(rt, Key::Enter, Mods::default());
    settle(rt);
    assert_eq!(count(rt), (3, ALPHAS));
    type_text(rt, "x");
    press(rt, Key::Backspace, Mods::default());
    super::find::pause(rt);
    assert_eq!(count(rt), (3, ALPHAS), "an edit taken back searches nothing new");
    cmd(rt, 'f');
    settle(rt);
    assert_eq!(count(rt), (3, ALPHAS), "⌘F on the open bar keeps it");
    press(rt, Key::Enter, Mods::default());
    settle(rt);
    assert_eq!(count(rt), (4, ALPHAS), "and Enter still steps");
}
