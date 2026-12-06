//! Find's overview ruler over the scroll's right edge while the bar has matches (`Transcript.tsx`'s ruler): the marks
//! `TranscriptView::ruler` places, the active match's row wider in the find colour, the rest small in the system
//! colour, each ringed in the canvas colour so it reads over the scroll thumb. A press on a mark makes that row's first
//! match the active one.

use rune::{El, col, el};

use super::ctx::RowCtx;
use crate::state::State;
use crate::state::transcript::TranscriptView;
use crate::tokens::transcript::{RULER_INSET, RULER_RING, RULER_TICK, RULER_TICK_CURRENT, RULER_W};
use crate::tokens::{radii, size};

/// The ruler `h` points tall, or nothing while find has no match.
pub fn ruler(tv: &TranscriptView, h: f32, cx: &RowCtx) -> Option<El> {
    let ticks = tv.ruler(h);
    if ticks.is_empty() {
        return None;
    }
    let p = cx.t.p;
    let marks = ticks.into_iter().map(|tick| {
        let ((w, th), inset, fill) =
            if tick.active { (RULER_TICK_CURRENT, size::ZERO, p.ruler_current) } else { (RULER_TICK, RULER_INSET, p.ruler_tick()) };
        let at = tick.row;
        let mark = el().key(format!("ruler-{at}")).label("Find match").size(w, th).radius(radii::PILL).fill(fill);
        let mark = mark.outline(RULER_RING, size::ZERO, p.ruler_ring());
        mark.pin(None, Some(tick.y), Some(inset), None).role("button").on_press(move |s: &mut State| s.find_row(at))
    });
    Some(col().key("find-ruler").w(RULER_W).pin(None, Some(size::ZERO), Some(size::ZERO), Some(size::ZERO)).children(marks))
}
