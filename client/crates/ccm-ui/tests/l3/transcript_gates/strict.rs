//! Every kept paint checked through a fast scroll: the runtime's strict paint keep (`support::strict`) panics naming
//! the subtree whose kept paint a release build would have drawn stale. Fractional wheel steps leave rows at
//! fractions of a device pixel, where a resting icon snapped to the pixel grid would differ, over every card in
//! Everything and down the torture sessions; and the known upstream failure, ticked tasks deep in the torture mix.

use ccm_domain::backend::transcript::{Block, TurnKind};
use ccm_ui::State;
use ccm_ui::tokens::WINDOW;
use rune::Runtime;

use super::{session, to_top};
use crate::session_rows::ns;
use crate::support::{data, sid};
use crate::support::{rect, settle};
use crate::transcript::{SCROLL, at_bottom, opened};

/// Wheels down `frames` frames (or to the bottom) at 1/120 s with fractional steps, then back up as far.
fn flick(rt: &mut Runtime<State>, frames: usize, what: &str) {
    to_top(rt);
    let [x, y, w, h] = rect(rt, SCROLL);
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(cx, cy);
    let mut down = 0;
    while down < frames && !at_bottom(rt) {
        rt.wheel(cx, cy, -STEPS[down % STEPS.len()]);
        rt.frame(FRAME_120);
        down += 1;
    }
    for up in 0..down {
        rt.wheel(cx, cy, STEPS[up % STEPS.len()]);
        rt.frame(FRAME_120);
    }
    settle(rt);
    assert_eq!(rt.paint_keep_mismatches(), 0, "{what}: a kept paint differed");
}

#[test]
fn a_fractional_fast_scroll_over_every_card_keeps_no_stale_paint() {
    for n in [0xe01, 0xe02] {
        let mut rt = session("cards", n, WINDOW);
        rt.update(|s, _| s.set_mode("everything"));
        settle(&mut rt);
        flick(&mut rt, WHOLE, &format!("cards {n:x}"));
    }
}

#[test]
fn a_fractional_fast_scroll_down_the_torture_sessions_keeps_no_stale_paint() {
    let mut rt = session("torture-formatting", 0xb01, WINDOW);
    flick(&mut rt, WHOLE, "the renderer's torture");
    let mut rt = session("torture-formatting", 0xb02, WINDOW);
    flick(&mut rt, LENGTHY, "torture at length");
}

/// Known upstream at 86df731: a ticked GFM task about ten lists and quotes deep fails the strict keep under a fractional
/// scroll (rune-kit's pixel-snapped ✓ is copied shifted; `docs/rune-cheatsheet.md` §14), so the torture mix's tasks are
/// open. Here they are ticked at even depths. Once this stops failing, tick the mix's own tasks (`ccm-core`
/// `torture/text.rs` `nested_mix`) and delete it.
#[test]
#[should_panic(expected = "/control would have copied what differs")]
fn a_ticked_task_deep_in_the_torture_mix_still_trips_the_strict_paint_keep() {
    let mut d = data("torture-formatting");
    let Some(t) = d.transcripts.get_mut(&sid(&ns(0xb01))) else { panic!("no torture session") };
    for turn in &mut t.turns {
        if let TurnKind::Assistant { blocks, .. } = &mut turn.kind {
            for block in blocks {
                if let Block::Text { text } = block {
                    *text = (0..MIX_DEPTH).step_by(2).fold(std::mem::take(text), |text, d| {
                        text.replace(&format!("[ ] task at depth {d}\n"), &format!("[x] task at depth {d}\n"))
                    });
                }
            }
        }
    }
    let mut rt = opened(d, &ns(0xb01), WINDOW).1;
    flick(&mut rt, WHOLE, "the torture mix ticked");
}

/// Levels in the torture mix.
const MIX_DEPTH: usize = 24;
const FRAME_120: f64 = 1.0 / 120.0;
/// Wheel steps in points, none a whole number of device pixels at scale 2.
const STEPS: [f32; 4] = [97.3, 141.7, 60.15, 213.45];
/// Frames enough to cross a whole session, and a stretch of the 2,000-turn one.
const WHOLE: usize = 4000;
const LENGTHY: usize = 600;
