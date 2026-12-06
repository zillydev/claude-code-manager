//! I4: a session opens at its newest turn and follows it while the last turn grows; scrolled up, a growing tail moves
//! nothing the reader sees. A jump lands its turn in view (a tall one from its top), and one that lands at the bottom
//! follows it from there.

use ccm_domain::backend::transcript::{Block, TranscriptDelta, TurnKind};

use ccm_ui::state::WindowEvent;

use super::{at_bottom, drawn_rows, long, opened, viewport, wheel};
use crate::support::{Seed, TestApp, elements, reply, settle};

/// The last turn with `more` appended to its text, as the CLI writing on would grow it.
fn grow_last(rt: &rune::Runtime<ccm_ui::State>, more: &str) -> TranscriptDelta {
    let Some(t) = rt.state.transcript() else { panic!("a transcript") };
    let mut last = t.turns.last().cloned().unwrap_or_else(|| panic!("turns"));
    match &mut last.kind {
        TurnKind::Assistant { blocks, .. } => blocks.push(Block::Text { text: more.into() }),
        TurnKind::User { text, .. } => text.push_str(more),
        _ => panic!("long-session ends on a prompt or a reply"),
    }
    TranscriptDelta { from: u32::try_from(t.turns.len() - 1).unwrap_or(u32::MAX), turns: vec![last], ..TranscriptDelta::default() }
}

/// The last turn grown by `more`, delivered to the window as the transcript's follower delivers a file's growth.
fn grow(rt: &mut rune::Runtime<ccm_ui::State>, more: &str) {
    let delta = grow_last(rt, more);
    let view = rt.state.transcript_view().view().unwrap_or_else(|| panic!("a view"));
    let key = rt.state.key().clone();
    rt.state.shared().deliver(&key, WindowEvent::TranscriptDelta { view, delta });
    for _ in 0..8 {
        rt.frame(1.0 / 60.0);
    }
    settle(rt);
}

#[test]
fn it_opens_at_the_newest_turn_and_follows_it_as_it_grows() {
    let mut app = long();
    let rt = &mut app.rt;
    assert!(at_bottom(rt), "a session opens at its end");
    let last = rt.state.transcript_view().rows().last().map(|r| r.key.clone()).unwrap_or_default();
    assert_eq!(drawn_rows(rt).last().map(|(k, _)| k.clone()), Some(last.clone()), "the newest turn shows");
    let paragraph = "\n\nAnother paragraph the reply streams in, long enough to wrap onto a second line of the column.";
    for _ in 0..3 {
        grow(rt, paragraph);
        assert!(at_bottom(rt), "the grown bottom stays in view");
    }
    let [_, vy, _, vh] = viewport(rt);
    let Some((_, [_, y, _, h])) = drawn_rows(rt).into_iter().find(|(k, _)| *k == last) else { panic!("the last row") };
    assert!(y + h <= vy + vh + 0.5, "the last row's bottom is on screen: {} > {}", y + h, vy + vh);
    assert_eq!(rt.paint_keep_mismatches(), 0);
}

#[test]
fn scrolled_up_a_growing_tail_moves_nothing_in_view() {
    let mut app = long();
    let rt = &mut app.rt;
    wheel(rt, 1200.0);
    assert!(!at_bottom(rt), "the reader left the bottom");
    let [_, vy, ..] = viewport(rt);
    let in_view: Vec<(String, [f32; 4])> = drawn_rows(rt).into_iter().filter(|(_, r)| r[1] >= vy).collect();
    let Some((first, before)) = in_view.first().cloned() else { panic!("rows in view") };
    grow(rt, "\n\nMore text far below the reader.");
    let Some((_, after)) = drawn_rows(rt).into_iter().find(|(k, _)| *k == first) else { panic!("{first} left") };
    assert!((after[1] - before[1]).abs() <= 0.5, "{first} moved from {} to {}", before[1], after[1]);
    assert!(!at_bottom(rt));
    assert_eq!(rt.paint_keep_mismatches(), 0);
}

#[test]
fn a_bookmark_opens_its_session_at_the_message_and_flashes_it() {
    let mut app = long();
    let long_id = app.sid("long");
    let rt = &mut app.rt;
    let rows = rt.state.transcript_view().rows();
    let Some(target) = rows.iter().filter(|r| r.key.starts_with("turn:")).nth(40).map(|r| (r.key.clone(), r.id.clone())) else {
        panic!("rows")
    };
    let (key, message) = target;
    rt.state.open_at(&long_id, message);
    settle(rt);
    let [_, vy, _, vh] = viewport(rt);
    let Some((_, [_, y, _, h])) = drawn_rows(rt).into_iter().find(|(k, _)| *k == key) else { panic!("{key} is not drawn") };
    assert!(y >= vy - 0.5 && y + h <= vy + vh + 0.5, "{key} lands in view");
    assert!(!at_bottom(rt), "a landing mid-session leaves the bottom");
    assert_eq!(rt.state.transcript_view().flashing(), Some(key.as_str()));
    for _ in 0..20 {
        rt.frame(0.1);
    }
    assert_eq!(rt.state.transcript_view().flashing(), None, "the flash ends after its 1600 ms");
}

#[test]
fn a_landing_on_the_newest_turn_follows_it_as_it_grows() {
    let mut app = long();
    let rt = &mut app.rt;
    wheel(rt, 2000.0);
    let Some(last) = rt.state.transcript_view().rows().iter().rev().find(|r| r.key.starts_with("turn:")).map(|r| r.id.clone()) else {
        panic!("rows")
    };
    let long_id = app.sid("long");
    let rt = &mut app.rt;
    rt.state.open_at(&long_id, last);
    settle(rt);
    assert!(at_bottom(rt), "the newest turn lands at the bottom");
    for _ in 0..2 {
        grow(rt, "\n\nMore of the reply, streamed in after the jump landed on it.");
        assert!(at_bottom(rt), "the bottom it landed on stays in view");
    }
    let tree = elements(rt);
    assert!(!tree.has("jump-latest") && !tree.has("jump-top"), "no buttons: the reader is at the bottom");
}

/// `shapes/long-line`'s reply of 120 sentences on one line, far taller than a narrow window, among thirty short exchanges.
const TALL: &str = "shapes/long-line";

/// Lands on the tall turn, second in its session, and checks its top shows, at most `JUMP_TOP` under the viewport's.
fn lands_from_its_top(app: &mut TestApp) {
    let (session, tall) = (app.sid(TALL), reply(TALL, 0));
    app.rt.state.open_at(&session, tall.clone());
    app.pump_until("the landing", |rt| rt.state.transcript_view().flashing().is_some());
    let rt = &mut app.rt;
    settle(rt);
    let Some(key) = rt.state.transcript_view().rows().iter().find(|r| r.id == tall).map(|r| r.key.clone()) else { panic!("the tall row") };
    let [_, vy, _, vh] = viewport(rt);
    let Some((_, [_, y, _, h])) = drawn_rows(rt).into_iter().find(|(k, _)| *k == key) else { panic!("{key} is not drawn") };
    assert!(h > vh, "the row is taller than the viewport: {h} <= {vh}");
    let top = ccm_ui::tokens::transcript::JUMP_TOP;
    assert!(y >= vy - 0.5 && y <= vy + top + 1.0, "its top lands in view, at most {top} under the viewport's: {y} vs {vy}");
}

/// A window short enough that the tall reply overflows it.
const SHORT: (f32, f32) = (820.0, 400.0);

#[test]
fn a_turn_taller_than_the_viewport_lands_from_its_top() {
    let mut app = opened(Seed::new().size(SHORT), TALL);
    lands_from_its_top(&mut app);
}

#[test]
fn a_window_that_showed_no_transcript_yet_lands_a_tall_turn_from_its_top() {
    let mut app = Seed::new().size(SHORT).start();
    assert!(app.rt.state.transcript_view().scroll.viewport().is_none(), "no transcript has laid out");
    lands_from_its_top(&mut app);
}

/// The transcript's scroll bar shows at rest whenever the turns overflow, whatever the system's "Show scroll bars"
/// (Tauri's `CustomScrollbar`, drawn so it never disappears), so a reader who opens a long session sees where they are.
#[test]
fn the_scroll_bar_shows_at_rest_over_a_long_session() {
    let app = long();
    let all = app.rt.elements();
    let bar = all.iter().find(|e| !e.exiting && e.path.ends_with(&format!("{}-scroll-area/scroll-bar", super::SCROLL)));
    assert!(bar.is_some_and(|b| b.opacity > 0.0 && b.rect[3] > 0.0), "the bar draws at rest: {bar:?}");
}
