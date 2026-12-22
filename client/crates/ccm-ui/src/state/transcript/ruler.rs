//! Find's overview ruler: a mark per row holding a match, as far down the strip as the row sits in the transcript by
//! the height cache, crowded marks thinned so none touches the one above (the active one keeping its place). Each tick
//! draws at a live offset, so rows measured while scrolling or jumping move ticks without running the view unless the
//! thinned set changes.

use rune::Live;

use super::{RowKind, TranscriptView};
use crate::tokens::size;
use crate::tokens::transcript::{MEASURE_SLOP, RULER_GAP, RULER_TICK, RULER_TICK_CURRENT};

/// A ruler mark: the row it stands for, its top down the strip, and whether the active match is in that row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tick {
    pub row: usize,
    pub y: f32,
    pub active: bool,
}

/// A matched row on the ruler.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Mark {
    row: usize,
    active: bool,
}

/// The overview ruler as placed: matched rows, strip height, thinned ticks and each tick's live offset.
#[derive(Default)]
pub(super) struct Ruler {
    marks: Vec<Mark>,
    h: f32,
    ticks: Vec<Tick>,
    drops: Vec<Live<[f32; 2]>>,
    moved: bool,
}

impl TranscriptView {
    /// Whether the find ruler has any marks to draw.
    pub fn has_ruler(&self) -> bool {
        !self.ruler.marks.is_empty()
    }

    /// The ruler's thinned ticks down its strip.
    pub fn ruler_ticks(&self) -> &[Tick] {
        &self.ruler.ticks
    }

    /// The live offset ruler tick `i` draws at: its `y` down the strip.
    pub fn ruler_drop(&self, i: usize) -> Option<&Live<[f32; 2]>> {
        self.ruler.drops.get(i)
    }

    /// The ruler's marks down a strip `h` points tall; none while find has no match.
    pub fn ruler(&self, h: f32) -> Vec<Tick> {
        if !self.ruler.ticks.is_empty() && (self.ruler.h - h).abs() <= MEASURE_SLOP {
            return self.ruler.ticks.clone();
        }
        self.thin_ruler(h)
    }

    /// Places the matched rows over the rows just built and updates their tick offsets.
    pub(super) fn place_ruler(&mut self) {
        self.ruler.marks.clear();
        if self.search.active().is_none() {
            self.ruler.ticks.clear();
            self.ruler.drops.clear();
            self.ruler.moved = false;
            return;
        }
        for (row, r) in self.rows.iter().enumerate() {
            let RowKind::Turn(tr) = &r.kind else { continue };
            if tr.found.is_empty() {
                continue;
            }
            self.ruler.marks.push(Mark { row, active: tr.found.iter().any(|f| f.active.is_some()) });
        }
        if self.ruler.h <= size::ZERO
            && let Some(v) = self.scroll.viewport()
        {
            self.ruler.h = v[3];
        }
        self.place_ruler_ticks();
    }

    /// The ruler strip laid out `h` tall; true when its thinned ticks changed, which only a view run draws.
    pub(super) fn ruler_sized(&mut self, h: f32) -> bool {
        if (self.ruler.h - h).abs() <= MEASURE_SLOP {
            return false;
        }
        self.ruler.h = h;
        self.place_ruler_ticks()
    }

    /// A row's measured height moved: the ruler's ticks are placed again on the next poll. True when the ruler shows.
    pub(super) fn ruler_moved(&mut self) -> bool {
        self.ruler.moved = !self.ruler.marks.is_empty();
        self.ruler.moved
    }

    /// Updates the placed ruler ticks' live offsets after rows moved, without re-thinning so scrolling never runs the
    /// view.
    pub(super) fn settle_ruler(&mut self) -> bool {
        if !self.ruler.moved {
            return false;
        }
        self.ruler.moved = false;
        if self.ruler.ticks.is_empty() || self.ruler.h <= size::ZERO {
            return false;
        }
        let summed = self.row_tops();
        let (tops, total) = (&summed.tops, summed.total);
        let h = self.ruler.h;
        let mut prev_bottom = f32::NEG_INFINITY;
        for (tick, drop) in self.ruler.ticks.iter_mut().zip(&self.ruler.drops) {
            let top = tops.get(tick.row).copied().unwrap_or_default();
            let at = if total > size::ZERO { (top / total).clamp(size::ZERO, size::FILL) } else { size::ZERO };
            let raw = (at * h).min(h - tick_h(tick.active)).max(size::ZERO);
            tick.y = raw.max(prev_bottom + RULER_GAP).min(h - tick_h(tick.active));
            prev_bottom = tick.y + tick_h(tick.active);
            drop.set([size::ZERO, tick.y]);
        }
        false
    }

    fn thin_ruler(&self, h: f32) -> Vec<Tick> {
        if self.ruler.marks.is_empty() {
            return Vec::new();
        }
        let summed = self.row_tops();
        let (tops, total) = (&summed.tops, summed.total);
        let tick = |m: &Mark| {
            let top = tops.get(m.row).copied().unwrap_or_default();
            let at = if total > size::ZERO { (top / total).clamp(size::ZERO, size::FILL) } else { size::ZERO };
            Tick { row: m.row, y: (at * h).min(h - tick_h(m.active)).max(size::ZERO), active: m.active }
        };
        let crowds = |above: &Tick, next: &Tick| next.y < above.y + tick_h(above.active) + RULER_GAP;
        let mut ticks: Vec<Tick> = Vec::with_capacity(self.ruler.marks.len());
        for next in self.ruler.marks.iter().map(tick) {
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

    fn place_ruler_ticks(&mut self) -> bool {
        self.ruler.moved = false;
        let ticks = self.thin_ruler(self.ruler.h);
        let regrouped = ticks.len() != self.ruler.ticks.len()
            || ticks.iter().zip(&self.ruler.ticks).any(|(a, b)| (a.row, a.active) != (b.row, b.active));
        self.ruler.drops.resize_with(ticks.len(), || Live::new([size::ZERO; 2]));
        for (tick, drop) in ticks.iter().zip(&self.ruler.drops) {
            drop.set([size::ZERO, tick.y]);
        }
        self.ruler.ticks = ticks;
        regrouped
    }
}

/// A mark's height down the strip.
fn tick_h(active: bool) -> f32 {
    if active { RULER_TICK_CURRENT.1 } else { RULER_TICK.1 }
}
