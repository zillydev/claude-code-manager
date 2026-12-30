//! Find's overview ruler over the scroll's right edge while the bar has matches: the marks `TranscriptView::ruler_ticks`
//! places, the active match's row wider in the find colour, the rest small in the system colour, each ringed in the
//! canvas colour so it reads over the scroll thumb and placed via a live offset. A press on a mark makes that row's
//! first match the active one.

use crate::WindowShell;
use rune::{El, Tx, col, el};

use super::ctx::RowCtx;
use crate::state::transcript::TranscriptView;
use crate::tokens::transcript::{RULER_INSET, RULER_RING, RULER_TICK, RULER_TICK_CURRENT, RULER_W};
use crate::tokens::{radii, size};

/// The ruler over the scroll's right edge, or nothing while find has no match.
pub fn ruler(tv: &TranscriptView, cx: &RowCtx) -> Option<El> {
    if !tv.has_ruler() {
        return None;
    }
    let p = cx.t.p;
    let marks = tv.ruler_ticks().iter().enumerate().map(|(i, tick)| {
        let ((w, th), inset, fill) =
            if tick.active { (RULER_TICK_CURRENT, size::ZERO, p.ruler_current) } else { (RULER_TICK, RULER_INSET, p.ruler_tick()) };
        let at = tick.row;
        let mark = el().key(format!("ruler-{at}")).label("Find match").size(w, th).radius(radii::PILL).fill(fill);
        let mark = mark.outline(RULER_RING, size::ZERO, p.ruler_ring());
        let mark = mark
            .pin(None, Some(size::ZERO), Some(inset), None)
            .role("button")
            .on_press(move |s: &mut WindowShell| s.session_mut().find_row(at));
        match tv.ruler_drop(i) {
            Some(drop) => mark.live_offset(drop),
            None => mark,
        }
    });
    Some(
        col()
            .key("find-ruler")
            .w(RULER_W)
            .pin(None, Some(size::ZERO), Some(size::ZERO), Some(size::ZERO))
            .on_layout_tx(|s: &mut WindowShell, rect, tx: &mut Tx| s.session_mut().ruler_laid_out(rect, tx))
            .children(marks),
    )
}
