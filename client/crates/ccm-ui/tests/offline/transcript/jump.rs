//! I7: each of the ↑/↓ buttons mounts only while the transcript scrolls and the reader is away from its end: ↑ alone at
//! the bottom, ↓ alone at the top, both between; a transcript that fits has none. ↑ reaches the top from the bottom, ↓
//! returns to the bottom. A hovered
//! button's arrow turns the accent with its ring. At any width the buttons sit right of the reading column, never over
//! its text.

use super::{at_bottom, long, long_in, open, opened, wheel};
use crate::support::{NARROW, Seed, click, elements, rect, settle};

fn shown(rt: &rune::Runtime<ccm_ui::WindowShell>) -> (bool, bool) {
    let tree = elements(rt);
    (tree.has("jump-top"), tree.has("jump-latest"))
}

#[test]
fn the_buttons_mount_by_where_the_reader_is() {
    let mut app = long();
    let rt = &mut app.rt;
    assert_eq!(shown(rt), (true, false), "only ↑ at the bottom");
    wheel(rt, 2000.0);
    assert_eq!(shown(rt), (true, true), "both between the ends");
    rt.update(|s, tx| s.session_mut().jump_top(tx));
    settle(rt);
    assert_eq!(shown(rt), (false, true), "only ↓ at the top");
    assert!(rt.state.session().transcript_view().scroll.at_top());
    click(rt, "jump-latest");
    settle(rt);
    assert!(at_bottom(rt), "↓ lands on the newest turn");
    assert_eq!(shown(rt), (true, false));
}

#[test]
fn up_reaches_the_top_from_the_bottom() {
    let mut app = long();
    let rt = &mut app.rt;
    assert!(at_bottom(rt));
    click(rt, "jump-top");
    settle(rt);
    assert!(rt.state.session().transcript_view().scroll.at_top(), "↑ at the bottom lands on the first turn");
    assert_eq!(shown(rt), (false, true));
}

#[test]
fn the_buttons_sit_right_of_the_reading_column_at_any_width() {
    for size in [ccm_ui::tokens::WINDOW, NARROW] {
        let mut app = long_in(Seed::new().size(size));
        let rt = &mut app.rt;
        wheel(rt, 2000.0);
        let turns = rt.elements().into_iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("turn:")));
        let end = turns.map(|e| e.rect[0] + e.rect[2]).fold(0.0, f32::max);
        assert!(end > 0.0, "{size:?}: turns are drawn");
        for key in ["jump-top", "jump-latest"] {
            let [bx, ..] = rect(rt, key);
            assert!(bx >= end, "{size:?}: {key} at {bx} covers the turns, which end at {end}: widen the column's jump room");
        }
    }
}

#[test]
fn a_transcript_that_fits_shows_no_buttons_whatever_the_scroll_last_said_of_its_bottom() {
    let mut app = opened(Seed::new(), "shapes/select");
    let rt = &mut app.rt;
    assert!(!rt.state.session().transcript_view().scroll.scrollable());
    assert_eq!(shown(rt), (false, false));
    // Rune reports the bottom only when it changes, so a report from before the rows shrank can stand.
    rt.update(|s, _| _ = s.session_mut().transcript_at_bottom(false));
    settle(rt);
    assert_eq!(shown(rt), (false, false), "nothing to scroll to: no buttons");
}

#[test]
fn up_goes_to_the_top() {
    let mut app = long();
    let rt = &mut app.rt;
    wheel(rt, 2000.0);
    click(rt, "jump-top");
    settle(rt);
    assert!(rt.state.session().transcript_view().scroll.at_top());
    let first = rt.state.session().transcript_view().rows().first().map(|r| r.key.clone()).unwrap_or_default();
    assert!(elements(rt).has(&first), "the first turn is built and shows");
}

#[test]
fn a_landing_mid_session_after_another_session_mounts_the_buttons() {
    let mut app = long();
    let turns: Vec<String> =
        app.rt.state.session().transcript_view().rows().iter().filter(|r| r.key.starts_with("turn:")).map(|r| r.id.clone()).collect();
    let Some(third) = turns.get(turns.len() / 3).cloned() else { panic!("rows") };
    let long_id = app.sid("long");
    open(&mut app, "torture-formatting");
    let rt = &mut app.rt;
    wheel(rt, 2000.0);
    assert_eq!(shown(rt), (true, true), "scrolled up in the other session");
    rt.state.session_mut().open_at(&long_id, third);
    app.pump_until("the long session's landing", |rt| {
        rt.state.session().transcript_view().session() == Some(&long_id) && rt.state.session().transcript_view().flashing().is_some()
    });
    let rt = &mut app.rt;
    settle(rt);
    assert!(!at_bottom(rt), "the landing is mid-session");
    assert_eq!(shown(rt), (true, true), "away from both ends: both buttons");
    click(rt, "jump-latest");
    settle(rt);
    assert_eq!(shown(rt), (true, false), "back at the bottom: only ↑");
}

#[test]
fn a_hovered_button_draws_its_arrow_in_the_accent() {
    let mut app = long();
    let rt = &mut app.rt;
    wheel(rt, 2000.0);
    let arrow = |rt: &rune::Runtime<ccm_ui::WindowShell>| {
        rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("/jump-latest/")).and_then(|e| e.text_color)
    };
    let p = ccm_ui::tokens::palette(true);
    assert_eq!(arrow(rt), Some(p.muted));
    let [x, y, w, h] = crate::support::rect(rt, "jump-latest");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    settle(rt);
    assert_eq!(arrow(rt), Some(p.accent), "the arrow takes the accent with the ring");
}
