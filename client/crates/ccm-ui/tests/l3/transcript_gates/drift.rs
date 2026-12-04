//! I5: a width change keeps the reader's place. At a third and half way down `long-session` and the 2,000-turn torture
//! session, half way down each `cards` session in Everything, and part way into a quoted passage taller than the view,
//! a resize to 820×560 and back, ⌘B collapsing and expanding the sidebar and a drag of its handle keep the first block
//! on screen within half a point on every frame, and no kept paint is stale after. At the bottom, a resize keeps the
//! bottom in view. Inside a tall list item the text still moves (an upstream gap this file pins).

use ccm_domain::backend::transcript::TurnKind;
use ccm_ui::State;
use ccm_ui::tokens::WINDOW;
use rune::{Key, KeyEvent, Mods, Runtime};

use super::{DRIFT, Shown, first_shown, holds_each_frame, nudge, place, session, to_fraction, to_top, wheel};
use crate::support::{NARROW, SCALE, drag, rect, settle};
use crate::transcript::{FRAME, SCROLL, at_bottom, drawn_rows, first_idle, idle_with, opened, reply, user};

/// Every width change the gate makes, the first block checked on every frame of each.
fn width_changes_hold(rt: &mut Runtime<State>, what: &str) {
    let was: Shown = first_shown(rt);
    for size in [NARROW, WINDOW] {
        rt.set_viewport(size, SCALE);
        holds_each_frame(rt, &was, &format!("{what}: resized to {size:?}"));
    }
    for step in ["collapsed", "expanded"] {
        rt.key(KeyEvent { key: Key::Command('b'), mods: Mods { cmd: true, ..Mods::default() } });
        holds_each_frame(rt, &was, &format!("{what}: sidebar {step}"));
    }
    for dx in [HANDLE_DRAG, -HANDLE_DRAG] {
        drag(rt, "sidebar-handle", dx);
        holds_each_frame(rt, &was, &format!("{what}: sidebar dragged {dx}"));
    }
    nudge(rt);
}

#[test]
fn the_reader_keeps_their_place_in_long_session_through_every_width_change() {
    for fraction in FRACTIONS {
        let mut rt = session("long-session", 0xa01, WINDOW);
        to_fraction(&mut rt, fraction);
        width_changes_hold(&mut rt, &format!("long-session at {fraction}"));
    }
}

#[test]
fn the_reader_keeps_their_place_in_the_torture_session_through_every_width_change() {
    for fraction in FRACTIONS {
        let mut rt = session("torture-formatting", 0xb02, WINDOW);
        to_fraction(&mut rt, fraction);
        width_changes_hold(&mut rt, &format!("torture at {fraction}"));
    }
}

#[test]
fn the_reader_keeps_their_place_among_every_card_through_every_width_change() {
    for n in [0xe01, 0xe02] {
        let mut rt = session("cards", n, WINDOW);
        rt.update(|s, _| s.set_mode("everything"));
        settle(&mut rt);
        to_fraction(&mut rt, CARDS_AT);
        width_changes_hold(&mut rt, &format!("cards {n:x} in Everything"));
    }
}

#[test]
fn part_way_into_a_turn_taller_than_the_view_the_reader_keeps_their_place() {
    let mut rt = session("torture-formatting", 0xb01, WINDOW);
    let key = part_way_into(&mut rt, TALL_PROMPT);
    width_changes_hold(&mut rt, &format!("part way into {key}"));
}

/// Known upstream at 86df731: rune-kit stretches a list item's text marker as tall as the item, and Rune's anchor walk
/// takes it, so a reader inside a tall item keeps the marker's top while the text they read moves. Once this fails,
/// Rune anchors past the marker: turn it into a `width_changes_hold` case.
#[test]
fn part_way_into_a_tall_list_item_the_marker_holds_in_place_of_the_text() {
    let paras: String = (0..LIST_PARAS).map(|n| format!("   Part {n} of the first step, {WRAPS}\n\n")).collect();
    let steps = format!("1. The first step.\n\n{paras}2. The second step.");
    let turns = vec![user("u1", LIST_PROMPT), reply("a1", &steps), user("u2", "Thanks."), reply("a2", "Any time.")];
    let mut rt = opened(idle_with(turns), first_idle(), WINDOW).1;
    let key = part_way_into(&mut rt, LIST_PROMPT);
    let was = first_shown(&rt);
    rt.set_viewport(NARROW, SCALE);
    settle(&mut rt);
    let now = place(&rt, &was.id);
    assert!(now.is_some_and(|y| (y - was.y).abs() > DRIFT), "{key}: {} held at {now:?}; see this test's note", was.id);
}

/// The view moved into the middle of the reply to `prompt` (a turn taller than the view, its rows above and below out
/// of view); the reply's key.
fn part_way_into(rt: &mut Runtime<State>, prompt: &str) -> String {
    to_top(rt);
    let key = reply_to(rt, prompt);
    let [_, top, _, h] = rect(rt, SCROLL);
    let drawn = |rt: &Runtime<State>| drawn_rows(rt).into_iter().find(|(k, _)| *k == key).map(|(_, r)| r);
    // Past the huge code block and the wide tables above it by the landing a jump makes, then by the wheel.
    let to = key.clone();
    rt.update(move |_, tx| tx.scroll_key_to(to, 0.0));
    settle(rt);
    let Some([_, y, _, rh]) = drawn(rt) else { panic!("{key} never scrolled into view") };
    assert!(rh > h, "{key} is taller than the view: {rh} ≤ {h}");
    wheel(rt, -(y - top + (rh - h) / 2.0));
    let Some([_, y, _, rh]) = drawn(rt) else { panic!("{key} left") };
    assert!(y < top && y + rh > top + h, "{key} runs past both edges of the view: {y} + {rh}");
    key
}

/// The key of the row replying to the prompt that says `prompt`.
fn reply_to(rt: &Runtime<State>, prompt: &str) -> String {
    let tv = rt.state.transcript_view();
    let asks = |turn: usize| matches!(&tv.turns()[turn].kind, TurnKind::User { text, .. } if text == prompt);
    let Some(at) = tv.rows().iter().position(|r| asks(r.turn)) else { panic!("no prompt {prompt:?}") };
    tv.rows().get(at + 1).map(|r| r.key.clone()).unwrap_or_else(|| panic!("nothing replies to {prompt:?}"))
}

#[test]
fn at_the_bottom_a_resize_keeps_the_bottom_in_view() {
    let mut rt = session("long-session", 0xa01, WINDOW);
    assert!(at_bottom(&rt), "a session opens at its end");
    for size in [NARROW, WINDOW] {
        rt.set_viewport(size, SCALE);
        for frame in 0..BOTTOM_FRAMES {
            rt.frame(FRAME);
            assert!(at_bottom(&rt), "resized to {size:?}, frame {frame}: left the bottom");
        }
        let [_, top, _, h] = rect(&rt, SCROLL);
        let Some((last, [_, y, _, rh])) = drawn_rows(&rt).pop() else { panic!("no rows") };
        assert!(y + rh <= top + h + 0.5, "resized to {size:?}: {last}'s bottom at {} is below the view's {}", y + rh, top + h);
    }
    nudge(&mut rt);
}

/// Where the gate places the reader, as fractions of the rows' height: a third of the way down and half way.
const FRACTIONS: [f32; 2] = [1.0 / 3.0, 0.5];
/// Half way down a cards session, among its diffs, shells and boxed bodies, opened whole.
const CARDS_AT: f32 = 0.5;
/// The torture reply of a quote holding a quote, taller than the view: its paragraphs above the reader rewrap with the
/// width, and the reader sits inside both quotes.
const TALL_PROMPT: &str = "Quote a long passage.";
/// A numbered step holding paragraphs enough to run past the view, each wrapping at every width.
const LIST_PROMPT: &str = "Walk me through it.";
const LIST_PARAS: usize = 30;
const WRAPS: &str = "saying enough to wrap onto a second line at every window width, so a narrower column reflows it";
const HANDLE_DRAG: f32 = 80.0;
const BOTTOM_FRAMES: usize = 30;
