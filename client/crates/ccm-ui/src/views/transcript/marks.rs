//! Find's matches painted where a row draws them (`index.html`'s `::highlight` rules): every match on the system
//! colour's tint, the active one filled in the find colour with its own text colour and keyed so the scroll can centre
//! it. Paint only: the text never reshapes. A match past what a clamped body shows is left unpainted.

use std::ops::Range;

use rune::{El, TextHighlight};
use rune_kit::markdown::Highlight;

use super::ctx::RowCtx;
use crate::state::find_bar::FIND_ACTIVE;
use crate::state::transcript::Found;
use crate::tokens::size;
use crate::transcript::find::Match;

/// `el` (a text, or an element holding one) whose text's bytes from `at` on draw `found`'s piece, with its matches
/// painted; a match past the text (a clamp's cut) is left out.
pub fn paint(el: El, found: Option<&Found>, at: usize, cx: &RowCtx) -> El {
    paint_by(el, found, |m| m.ranges.iter().map(|r| r.start + at..r.end + at).collect(), cx)
}

/// `el` drawing bytes `shown` of `found`'s piece: the parts of its matches inside them.
pub fn paint_part(el: El, found: Option<&Found>, shown: Range<usize>, cx: &RowCtx) -> El {
    let inside = move |m: &Match| {
        let clipped = m.ranges.iter().map(|r| r.start.max(shown.start)..r.end.min(shown.end));
        clipped.filter(|r| r.start < r.end).map(|r| r.start - shown.start..r.end - shown.start).collect()
    };
    paint_by(el, found, inside, cx)
}

/// `el` drawing the first `len` bytes of the first block a Markdown piece renders (a collapsed `∴` line).
pub fn paint_first_line(el: El, found: Option<&Found>, len: usize, cx: &RowCtx) -> El {
    paint_by(el, found, |m| m.shown.clone().filter(|(b, r)| *b == 0 && r.end <= len).map(|(_, r)| r).into_iter().collect(), cx)
}

/// `el` with each of `found`'s matches painted over the bytes `place` puts it at in `el`'s text.
fn paint_by(el: El, found: Option<&Found>, place: impl Fn(&Match) -> Vec<Range<usize>>, cx: &RowCtx) -> El {
    let Some(f) = found else { return el };
    let p = cx.t.p;
    let mut marks: Vec<TextHighlight> = Vec::new();
    for (i, m) in f.matches.iter().enumerate() {
        let active = f.active == Some(i);
        for r in place(m) {
            let mark = TextHighlight::new(r, if active { p.find_active } else { p.match_bg }).pad(size::ZERO).radius(size::ZERO);
            marks.push(if active { mark.color(p.find_active_text).key(FIND_ACTIVE) } else { mark });
        }
    }
    if marks.is_empty() {
        return el;
    }
    el.highlight_texts(|_| marks.clone())
}

/// `found`'s matches for a Markdown document drawing source bytes `shown` of its piece, shifted to start there.
pub fn markdown(found: Option<&Found>, shown: Range<usize>) -> Vec<(Vec<Range<usize>>, Highlight)> {
    let Some(f) = found else { return Vec::new() };
    let inside = |r: &Range<usize>| r.start >= shown.start && r.end <= shown.end;
    f.matches
        .iter()
        .enumerate()
        .filter(|(_, m)| m.ranges.iter().all(inside))
        .map(|(i, m)| {
            let moved = m.ranges.iter().map(|r| r.start - shown.start..r.end - shown.start).collect();
            let mark = if f.active == Some(i) { Highlight::current().key(FIND_ACTIVE) } else { Highlight::new() };
            (moved, mark.pad(size::ZERO).radius(size::ZERO))
        })
        .collect()
}
