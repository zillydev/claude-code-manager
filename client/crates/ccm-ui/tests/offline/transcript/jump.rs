//! I7: the ↑/↓ buttons mount only while the transcript scrolls and the reader is away from that end: none at the
//! bottom, ↓ alone at the top, both between; a transcript that fits has none. ↓ returns to the bottom. A hovered
//! button's arrow turns the accent with its ring.

use super::{at_bottom, long, open, opened, wheel};
use crate::support::{Seed, click, elements, settle};

fn shown(rt: &rune::Runtime<ccm_ui::State>) -> (bool, bool) {
    let tree = elements(rt);
    (tree.has("jump-top"), tree.has("jump-latest"))
}

#[test]
fn the_buttons_mount_by_where_the_reader_is() {
    let mut app = long();
    let rt = &mut app.rt;
    assert_eq!(shown(rt), (false, false), "none at the bottom");
    wheel(rt, 2000.0);
    assert_eq!(shown(rt), (true, true), "both between the ends");
    rt.update(|s, tx| s.jump_top(tx));
    settle(rt);
    assert_eq!(shown(rt), (false, true), "only ↓ at the top");
    assert!(rt.state.transcript_view().scroll.at_top());
    click(rt, "jump-latest");
    settle(rt);
    assert!(at_bottom(rt), "↓ lands on the newest turn");
    assert_eq!(shown(rt), (false, false));
}

#[test]
fn a_transcript_that_fits_shows_no_buttons_whatever_the_scroll_last_said_of_its_bottom() {
    let mut app = opened(Seed::new(), "shapes/select");
    let rt = &mut app.rt;
    assert!(!rt.state.transcript_view().scroll.scrollable());
    assert_eq!(shown(rt), (false, false));
    // Rune reports the bottom only when it changes, so a report from before the rows shrank can stand.
    rt.update(|s, _| _ = s.transcript_at_bottom(false));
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
    assert!(rt.state.transcript_view().scroll.at_top());
    let first = rt.state.transcript_view().rows().first().map(|r| r.key.clone()).unwrap_or_default();
    assert!(elements(rt).has(&first), "the first turn is built and shows");
}

#[test]
fn a_landing_mid_session_after_another_session_mounts_the_buttons() {
    let mut app = long();
    let turns: Vec<String> =
        app.rt.state.transcript_view().rows().iter().filter(|r| r.key.starts_with("turn:")).map(|r| r.id.clone()).collect();
    let Some(third) = turns.get(turns.len() / 3).cloned() else { panic!("rows") };
    let long_id = app.sid("long");
    open(&mut app, "torture-formatting");
    let rt = &mut app.rt;
    wheel(rt, 2000.0);
    assert_eq!(shown(rt), (true, true), "scrolled up in the other session");
    rt.state.open_at(&long_id, third);
    app.pump_until("the long session's landing", |rt| {
        rt.state.transcript_view().session() == Some(&long_id) && rt.state.transcript_view().flashing().is_some()
    });
    let rt = &mut app.rt;
    settle(rt);
    assert!(!at_bottom(rt), "the landing is mid-session");
    assert_eq!(shown(rt), (true, true), "away from both ends: both buttons");
    click(rt, "jump-latest");
    settle(rt);
    assert_eq!(shown(rt), (false, false), "back at the bottom: none");
}

#[test]
fn a_hovered_button_draws_its_arrow_in_the_accent() {
    let mut app = long();
    let rt = &mut app.rt;
    wheel(rt, 2000.0);
    let arrow = |rt: &rune::Runtime<ccm_ui::State>| {
        rt.elements().into_iter().find(|e| !e.exiting && e.path.contains("/jump-latest/")).and_then(|e| e.text_color)
    };
    let p = ccm_ui::tokens::palette(true);
    assert_eq!(arrow(rt), Some(p.muted));
    let [x, y, w, h] = crate::support::rect(rt, "jump-latest");
    rt.pointer_move(x + w / 2.0, y + h / 2.0);
    settle(rt);
    assert_eq!(arrow(rt), Some(p.accent), "the arrow takes the accent with the ring");
}
