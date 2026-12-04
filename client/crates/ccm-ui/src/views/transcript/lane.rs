//! The mark lane over the scroll's right edge, just left of its bar (`MarkLane.tsx`): a tick per mark, ⑂ in the
//! accent for forks (a green dot when also bookmarked), ⚑ in green for a bookmark, ⮌ dim for where this fork began,
//! crowded marks one accent tick with their count, dashed when the mode hides every message it stands for. A press
//! jumps to its message. The lane dims while the find bar is open.

use rune::{El, Icon, Tx, col, el, row, text};

use super::ctx::RowCtx;
use crate::state::State;
use crate::state::transcript::{LaneMark, LaneTick, TranscriptView};
use crate::tokens::glyphs::{FLAG, FORK_LANE, UNDO};
use crate::tokens::transcript::{
    LANE_COUNT_MAX, LANE_DASH, LANE_DOT, LANE_DOT_OUT, LANE_ICON, LANE_RIGHT, LANE_TICK, LANE_TICK_LEFT, LANE_W,
};
use crate::tokens::{opacity, radii, size};
use crate::views::parts::{button, glyph};

/// The lane over the scroll, or nothing without marks.
pub fn lane(tv: &TranscriptView, dimmed: bool, cx: &RowCtx) -> Option<El> {
    if tv.lane().is_empty() {
        return None;
    }
    let inset = cx.t.space.sm;
    let ticks = tv.lane_ticks().iter().enumerate().map(|(i, tick)| self::tick(tv, i, tick, cx));
    let strip = col()
        .key("mark-lane")
        .role("group")
        .label("Marks")
        .w(LANE_W)
        .pin(None, Some(inset), Some(LANE_RIGHT), Some(inset))
        .opacity(if dimmed { opacity::LANE_DIMMED } else { opacity::SHOWN })
        .on_layout_tx(|s: &mut State, rect, tx: &mut Tx| s.lane_laid_out(rect, tx))
        .children(ticks);
    Some(strip)
}

/// Tick `i`, pinned at the strip's top and dropped to its place by its live offset.
fn tick(tv: &TranscriptView, i: usize, tick: &LaneTick, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let marks: Vec<&LaneMark> = tick.marks.iter().filter_map(|&i| tv.lane().get(i)).collect();
    let title = marks.iter().map(|m| m.title.as_str()).collect::<Vec<_>>().join("\n");
    let first = tick.marks.first().copied().unwrap_or_default();
    let mut b = button(row().key(format!("tick-{first}")).label(title.clone()).help(title))
        .size(LANE_TICK, LANE_TICK)
        .center()
        .radius(radii::CONTROL)
        .pin(Some(LANE_TICK_LEFT), Some(size::ZERO), None, None);
    if let Some(drop) = tv.tick_drop(i) {
        b = b.live_offset(drop);
    }
    let ink = match marks.as_slice() {
        [one] => {
            let (icon, c): (&'static Icon, _) = if one.forks > 0 {
                (&FORK_LANE, p.mark_fork())
            } else if one.bookmarked {
                (&FLAG, p.mark_bookmark())
            } else {
                (&UNDO, p.mark_origin())
            };
            b = b.child(glyph(icon, LANE_ICON).color(c));
            if one.forks > 0 && one.bookmarked {
                let dot = el().key("tick-bookmark").size(LANE_DOT, LANE_DOT).radius(radii::PILL).fill(p.mark_bookmark());
                b = b.child(dot.pin(None, Some(LANE_DOT_OUT), Some(LANE_DOT_OUT), None));
            }
            c
        }
        many => {
            let n = many.len();
            let count = if n > LANE_COUNT_MAX { format!("{LANE_COUNT_MAX}+") } else { n.to_string() };
            b = b.fill(p.accent).child(text(count).font(cx.t.font.t.tick).color(p.bg));
            p.bg
        }
    };
    // CSS's dashed outline: in the tick's ink (a count's, on a merged one), just outside its box.
    if tv.all_hidden(&tick.marks) {
        let out = -size::BORDER;
        let frame = el().key("dashed").radius(radii::CONTROL).border(size::BORDER, ink).border_dash(LANE_DASH.0, LANE_DASH.1);
        b = b.child(frame.pin(Some(out), Some(out), Some(out), Some(out)));
    }
    match tv.tick_target(&tick.marks).map(str::to_owned) {
        Some(target) => b.on_press(move |s: &mut State| s.jump_to_mark(target.clone())),
        None => b,
    }
}
