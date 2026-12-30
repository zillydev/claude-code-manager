//! I5: a width change keeps the reader's place. At a third and half way down the 2,000-turn session and the torture
//! session, half way down each captured card session in Everything, and part way into the torture reply taller than the
//! view, a resize to 820×560 and back, ⌘B collapsing and expanding the sidebar and a drag of its handle keep the first
//! block on screen within half a point on every frame, and no kept paint is stale after. At the bottom, a resize keeps
//! the bottom in view.

use ccm_domain::backend::transcript::TurnKind;
use ccm_ui::WindowShell;
use ccm_ui::tokens::WINDOW;
use rune::{Key, KeyEvent, Mods, Runtime};

use super::{Shown, first_shown, holds_each_frame, nudge, session, to_fraction, to_top, wheel};
use crate::support::{NARROW, SCALE, drag, rect, settle};
use crate::transcript::{FRAME, SCROLL, at_bottom, drawn_rows, long};

/// Every width change the gate makes, the first block checked on every frame of each.
fn width_changes_hold(rt: &mut Runtime<WindowShell>, what: &str) {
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
fn the_reader_keeps_their_place_in_the_long_session_through_every_width_change() {
    for fraction in FRACTIONS {
        let mut app = long();
        to_fraction(&mut app.rt, fraction);
        width_changes_hold(&mut app.rt, &format!("the 2,000-turn session at {fraction}"));
    }
}

#[test]
fn the_reader_keeps_their_place_in_the_torture_session_through_every_width_change() {
    for fraction in FRACTIONS {
        let mut app = session("torture-formatting", WINDOW);
        to_fraction(&mut app.rt, fraction);
        width_changes_hold(&mut app.rt, &format!("torture at {fraction}"));
    }
}

#[test]
fn the_reader_keeps_their_place_among_every_card_through_every_width_change() {
    for name in ["claude-tool-cards", "agy-tool-cards"] {
        let mut app = session(name, WINDOW);
        app.rt.update(|s, _| s.session_mut().set_mode("everything"));
        settle(&mut app.rt);
        to_fraction(&mut app.rt, CARDS_AT);
        width_changes_hold(&mut app.rt, &format!("{name} in Everything"));
    }
}

#[test]
fn part_way_into_a_turn_taller_than_the_view_the_reader_keeps_their_place() {
    let mut app = session("torture-formatting", WINDOW);
    let tall = crate::support::messages("torture-formatting").into_iter().filter(|m| m.user).nth(1).map(|m| m.text).unwrap_or_default();
    let key = part_way_into(&mut app.rt, &tall);
    width_changes_hold(&mut app.rt, &format!("part way into {key}"));
}

/// The view moved into the middle of the reply to `prompt` (a turn taller than the view, its rows above and below out
/// of view); the reply's key.
fn part_way_into(rt: &mut Runtime<WindowShell>, prompt: &str) -> String {
    to_top(rt);
    let key = reply_to(rt, prompt);
    let [_, top, _, h] = rect(rt, SCROLL);
    let drawn = |rt: &Runtime<WindowShell>| drawn_rows(rt).into_iter().find(|(k, _)| *k == key).map(|(_, r)| r);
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
fn reply_to(rt: &Runtime<WindowShell>, prompt: &str) -> String {
    let tv = rt.state.session().transcript_view();
    let asks = |turn: usize| matches!(&tv.turns()[turn].kind, TurnKind::User { text, .. } if text == prompt);
    let Some(at) = tv.rows().iter().position(|r| asks(r.turn)) else { panic!("no prompt {prompt:?}") };
    tv.rows().get(at + 1).map(|r| r.key.clone()).unwrap_or_else(|| panic!("nothing replies to {prompt:?}"))
}

#[test]
fn at_the_bottom_a_resize_keeps_the_bottom_in_view() {
    let mut app = long();
    let rt = &mut app.rt;
    assert!(at_bottom(rt), "a session opens at its end");
    for size in [NARROW, WINDOW] {
        rt.set_viewport(size, SCALE);
        for frame in 0..BOTTOM_FRAMES {
            rt.frame(FRAME);
            assert!(at_bottom(rt), "resized to {size:?}, frame {frame}: left the bottom");
        }
        let [_, top, _, h] = rect(rt, SCROLL);
        let Some((last, [_, y, _, rh])) = drawn_rows(rt).pop() else { panic!("no rows") };
        assert!(y + rh <= top + h + 0.5, "resized to {size:?}: {last}'s bottom at {} is below the view's {}", y + rh, top + h);
    }
    nudge(rt);
}

/// Where the gate places the reader, as fractions of the rows' height: a third of the way down and half way.
const FRACTIONS: [f32; 2] = [1.0 / 3.0, 0.5];
/// Half way down a cards session, among its diffs, shells and boxed bodies, opened whole.
const CARDS_AT: f32 = 0.5;
const HANDLE_DRAG: f32 = 80.0;
const BOTTOM_FRAMES: usize = 30;
