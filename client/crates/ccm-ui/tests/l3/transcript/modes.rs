//! A mode switch keeps the reader's place (`useTranscriptScroll.ts`): scrolled up, the row at the top of the view stays
//! where it is while the rows around it open or close, or, when the new mode hides it, the next row it keeps takes
//! its place; at the bottom, the view stays at the bottom.

use ccm_ui::State;
use rune::Runtime;

use ccm_domain::backend::transcript::TurnKind;

use super::{at_bottom, drawn_rows, first_idle, idle_with, long, opened, reply, turn, user, viewport, wheel};
use crate::support::{cmd_shift, settle};

/// The first row the viewport shows, and its top below the viewport's.
fn top(rt: &Runtime<State>) -> (String, f32) {
    let [_, y, _, _] = viewport(rt);
    let Some((key, rect)) = drawn_rows(rt).into_iter().find(|(_, r)| r[1] + r[3] > y) else { panic!("no rows drawn") };
    (key, rect[1] - y)
}

/// Row `key`'s top below the viewport's, while it is drawn.
fn top_of(rt: &Runtime<State>, key: &str) -> Option<f32> {
    let [_, y, _, _] = viewport(rt);
    drawn_rows(rt).into_iter().find(|(k, _)| k == key).map(|(_, r)| r[1] - y)
}

#[test]
fn a_mode_switch_keeps_the_row_at_the_top_of_the_view_in_place() {
    let (_b, mut rt) = long();
    for _ in 0..6 {
        wheel(&mut rt, 700.0);
    }
    let (key, at) = top(&rt);
    rt.update(|s, _| s.set_mode("everything"));
    settle(&mut rt);
    let now = top_of(&rt, &key).unwrap_or_else(|| panic!("{key} left the view"));
    assert!((now - at).abs() <= 0.5, "{key} sat {at} below the top and now {now}");
    assert_eq!(rt.paint_keep_mismatches(), 0);
}

#[test]
fn a_mode_hiding_the_row_on_top_puts_the_next_row_it_keeps_there() {
    let mut turns = Vec::new();
    for i in 0..12 {
        turns.push(user(&format!("u{i}"), "Go on."));
        turns.push(turn(&format!("s{i}"), TurnKind::System { text: format!("System note {i}.") }));
        turns.push(reply(&format!("a{i}"), &"A reply line.\n\n".repeat(6)));
    }
    let (_b, mut rt) = opened(idle_with(turns), first_idle(), ccm_ui::tokens::WINDOW);
    rt.update(|_, tx| tx.scroll_key_to("turn:s5", 0.0));
    settle(&mut rt);
    assert_eq!(top(&rt).0, "turn:s5");
    let at = top_of(&rt, "turn:s5").unwrap_or_default();
    cmd_shift(&mut rt, 'd');
    settle(&mut rt);
    assert_eq!(rt.state.mode().id, "conversation", "⇧⌘D steps on from Default");
    let now = top_of(&rt, "turn:a5").unwrap_or_else(|| panic!("a5 left the view"));
    assert!((now - at).abs() <= 0.5, "the system line's place went to the reply after it: {at} vs {now}");
}

#[test]
fn a_mode_switch_at_the_bottom_stays_at_the_bottom() {
    let (_b, mut rt) = long();
    assert!(at_bottom(&rt));
    rt.update(|s, _| s.set_mode("everything"));
    settle(&mut rt);
    assert!(at_bottom(&rt), "Everything's taller rows leave the bottom in view");
    rt.update(|s, _| s.set_mode("conversation"));
    settle(&mut rt);
    assert!(at_bottom(&rt));
}

/// A jump the mode missed looks again when the mode changes (`useTranscriptJump.ts`): a mode that draws the message
/// lands on it and the banner goes, rather than naming a mode that draws it.
#[test]
fn a_jump_the_mode_missed_lands_once_another_mode_draws_its_message() {
    let (_b, mut rt) = long();
    rt.update(|s, _| s.set_mode("conversation"));
    settle(&mut rt);
    let tv = rt.state.transcript_view();
    let Some(target) = tv.lane().iter().find(|m| m.hidden).map(|m| m.target.clone()) else { panic!("no hidden mark") };
    rt.update(|s, _| s.jump_to_mark(target.clone()));
    settle(&mut rt);
    assert!(rt.state.transcript_view().miss().is_some(), "Conversation hides it");

    rt.update(|s, _| s.set_mode("everything"));
    settle(&mut rt);
    let tv = rt.state.transcript_view();
    assert_eq!(tv.miss(), None, "Everything draws it: no banner");
    let landed = tv.rows().iter().find(|r| Some(r.key.as_str()) == tv.flashing()).map(|r| tv.turns()[r.turn].uuid.clone());
    assert_eq!(landed, Some(target), "the jump lands on it");
}
