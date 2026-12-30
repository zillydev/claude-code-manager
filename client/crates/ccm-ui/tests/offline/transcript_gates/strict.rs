//! Every kept paint checked through a fast scroll: the runtime's strict paint keep (`support::strict`) panics naming
//! the subtree whose kept paint a release build would have drawn stale. Fractional wheel steps leave rows at
//! fractions of a device pixel, where a resting icon snapped to the pixel grid would differ, over every captured card
//! session in Everything, down the torture session and a stretch of the 2,000-turn one.

use ccm_ui::WindowShell;
use ccm_ui::tokens::WINDOW;
use rune::Runtime;

use super::{session, to_top};
use crate::support::{rect, settle};
use crate::transcript::{SCROLL, at_bottom, long};

/// Wheels down `frames` frames (or to the bottom) at 1/120 s with fractional steps, then back up as far.
fn flick(rt: &mut Runtime<WindowShell>, frames: usize, what: &str) {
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
    for name in ["claude-tool-cards", "claude-edit-diff", "claude-subagent-badges", "agy-tool-cards"] {
        let mut app = session(name, WINDOW);
        app.rt.update(|s, _| s.session_mut().set_mode("everything"));
        settle(&mut app.rt);
        flick(&mut app.rt, WHOLE, name);
    }
}

#[test]
fn a_fractional_fast_scroll_down_the_torture_and_long_sessions_keeps_no_stale_paint() {
    let mut app = session("torture-formatting", WINDOW);
    flick(&mut app.rt, WHOLE, "the renderer's torture");
    let mut app = long();
    flick(&mut app.rt, LENGTHY, "the 2,000-turn session");
}

const FRAME_120: f64 = 1.0 / 120.0;
/// Wheel steps in points, none a whole number of device pixels at scale 2.
const STEPS: [f32; 4] = [97.3, 141.7, 60.15, 213.45];
/// Frames enough to cross a whole session, and a stretch of the 2,000-turn one.
const WHOLE: usize = 4000;
const LENGTHY: usize = 600;
