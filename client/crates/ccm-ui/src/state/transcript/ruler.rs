//! Find's overview ruler: a mark per row holding a match, as far down the strip as the row sits in the transcript by
//! the height cache. Placed whenever the rows are built, as Tauri's `gutterMarks` runs when the matches, the active one
//! or a reveal change, so rows measured on the scroll path never move it and never run the view.

use super::{RowKind, TranscriptView};
use crate::tokens::size;
use crate::tokens::transcript::{RULER_TICK, RULER_TICK_CURRENT};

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
        let tick = |m: &Mark| {
            let th = if m.active { RULER_TICK_CURRENT.1 } else { RULER_TICK.1 };
            Tick { row: m.row, y: (m.at * h).min(h - th).max(size::ZERO), active: m.active }
        };
        self.ruler.iter().map(tick).collect()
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
