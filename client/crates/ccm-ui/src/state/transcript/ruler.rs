//! Find's overview ruler: a mark per row holding a match, as far down the strip as the row sits in the transcript by
//! the height cache, crowded marks thinned so none touches the one above (the active one keeping its place). Placed whenever the rows are built, as Tauri's `gutterMarks` runs when the matches, the active one
//! or a reveal change, so rows measured on the scroll path never move it and never run the view.

use super::{RowKind, TranscriptView};
use crate::tokens::size;
use crate::tokens::transcript::{RULER_GAP, RULER_TICK, RULER_TICK_CURRENT};

/// A ruler mark: the row it stands for, its top down the strip, and whether the active match is in that row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tick {
    pub row: usize,
    pub y: f32,
    pub active: bool,
}

/// A mark as placed: its top as a fraction of the rows' total height.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Mark {
    row: usize,
    at: f32,
    active: bool,
}

impl TranscriptView {
    /// The ruler's marks down a strip `h` points tall; none while find has no match.
    pub fn ruler(&self, h: f32) -> Vec<Tick> {
        let tick = |m: &Mark| Tick { row: m.row, y: (m.at * h).min(h - tick_h(m.active)).max(size::ZERO), active: m.active };
        let crowds = |above: &Tick, next: &Tick| next.y < above.y + tick_h(above.active) + RULER_GAP;
        let mut ticks: Vec<Tick> = Vec::with_capacity(self.ruler.len());
        for next in self.ruler.iter().map(tick) {
            if next.active {
                while ticks.last().is_some_and(|above| crowds(above, &next)) {
                    ticks.pop();
                }
                ticks.push(next);
            } else if !ticks.last().is_some_and(|above| crowds(above, &next)) {
                ticks.push(next);
            }
        }
        ticks
    }

    /// Places the marks over the rows just built.
    pub(super) fn place_ruler(&mut self) {
        self.ruler.clear();
        if self.search.active().is_none() {
            return;
        }
        let summed = self.heights.tops(&self.rows, self.turns(), self.version);
        let total = summed.total;
        for (row, (r, &top)) in self.rows.iter().zip(&summed.tops).enumerate() {
            let RowKind::Turn(tr) = &r.kind else { continue };
            if tr.found.is_empty() {
                continue;
            }
            let at = if total > size::ZERO { (top / total).clamp(size::ZERO, size::FILL) } else { size::ZERO };
            self.ruler.push(Mark { row, at, active: tr.found.iter().any(|f| f.active.is_some()) });
        }
    }
}

/// A mark's height down the strip.
fn tick_h(active: bool) -> f32 {
    if active { RULER_TICK_CURRENT.1 } else { RULER_TICK.1 }
}
