//! The mark lane beside the scroll: a mark per forked, bookmarked or fork-origin message, placed as far down the lane
//! as its row sits by the height cache (a fork's or fork origin's the divider under its message, a bookmark's the
//! message's top), merged into counted ticks where they crowd; none on a branch view (I8). Ticks
//! are placed again when the rows are built, the strip resizes or a row's measured height moves; each tick draws at a
//! live offset, so a move that keeps the same merges never runs the view (the scroll path measures). ⌘]/⌘[ step through
//! the drawn marks by `marks::step_target`, wrapping, and carry on from the last step while the view has not moved
//! since it landed. Where the view is, for that, is its first row and where that row draws: the list's offsets and the
//! cache's tops both shift as rows above are measured while nothing on screen moves.

use ccm_domain::appearance::Mode;
use ccm_domain::marks::{LastStep, MIN_GAP_PX, Mark, STILL_PX, StepDir, mark_title, merge_ticks, step_target, turn_snippet};
use rune::Live;

use super::{RowKind, TranscriptView};
use crate::tokens::transcript::{LANE_TICK, LANE_W, MEASURE_SLOP};
use crate::tokens::{Theme, size};

/// A mark as the lane draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneMark {
    /// The row the tick sits on and a press lands on (`mark_row`).
    pub row: usize,
    /// The marked message (a mode-hidden one's own, not the turn the tick sits on), which a press on a hidden mark jumps
    /// to for its banner.
    pub target: String,
    pub hidden: bool,
    pub forks: usize,
    pub bookmarked: bool,
    pub origin: bool,
    /// Its tooltip: what marks it and what the message says.
    pub title: String,
}

/// A tick down the lane: its top, and the marks it stands for (several where they crowd).
#[derive(Clone, Debug, PartialEq)]
pub struct LaneTick {
    pub y: f32,
    pub marks: Vec<usize>,
}

/// The lane as placed: its marks, the strip's height, the ticks down it, and the live offset each tick draws at.
#[derive(Default)]
pub(super) struct Lane {
    marks: Vec<LaneMark>,
    h: f32,
    ticks: Vec<LaneTick>,
    drops: Vec<Live<[f32; 2]>>,
    /// A row's measured height moved since the ticks were placed.
    moved: bool,
}

/// The last step and, once its landing settled, where it left the view; until then, where the last poll saw it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Step {
    index: usize,
    at: Option<Place>,
    seen: Option<Place>,
}

/// Where the view is: the first row it shows, and that row's top in the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Place {
    pub(super) row: usize,
    pub(super) y: f32,
}

impl TranscriptView {
    pub fn lane(&self) -> &[LaneMark] {
        &self.lane.marks
    }

    /// The scroll's right padding under theme `t`, which grows by the lane while it shows.
    pub fn pad_right(&self, t: &Theme) -> f32 {
        t.chat().pad_right + if self.lane().is_empty() { size::ZERO } else { LANE_W }
    }

    /// The reading column's width at the scroll's last layout under theme `t`: the pane less the scroll's padding, at
    /// most the column's setting.
    pub fn text_w(&self, t: &Theme) -> Option<f32> {
        let v = self.scroll.viewport()?;
        let w = (v[2] - t.chat().pad_left - self.pad_right(t) - 2.0 * t.jump_room()).max(size::ZERO);
        Some(t.reading_w.map_or(w, |r| r.min(w)))
    }

    /// The lane's ticks down its strip: each mark as far down as its row's top in the rows' total height, capped a
    /// tick above the end, and marks closer than `MIN_GAP_PX` merged into one.
    pub fn lane_ticks(&self) -> &[LaneTick] {
        &self.lane.ticks
    }

    /// The live offset tick `i` draws at: its `y` down the strip.
    pub fn tick_drop(&self, i: usize) -> Option<&Live<[f32; 2]>> {
        self.lane.drops.get(i)
    }

    /// The mark a press on a tick standing for `marks` jumps to (`jump_to_mark`): the first drawn one, else the first.
    pub fn tick_target(&self, marks: &[usize]) -> Option<&str> {
        let all = || marks.iter().filter_map(|&i| self.lane.marks.get(i));
        all().find(|m| !m.hidden).or_else(|| all().next()).map(|m| m.target.as_str())
    }

    /// Whether every mark a tick stands for is hidden by the mode: its outline is dashed.
    pub fn all_hidden(&self, marks: &[usize]) -> bool {
        marks.iter().all(|&i| self.lane.marks.get(i).is_some_and(|m| m.hidden))
    }

    /// The lane's marks over the rows just built, and their ticks; none on a branch view.
    pub(super) fn place_lane(&mut self, mode: &Mode) {
        self.lane.marks.clear();
        if let Some(t) = self.transcript.as_ref().filter(|t| t.branch.is_none()) {
            let mut above = 0;
            for m in &self.marks.marks {
                let Some(&turn) = self.kept.get(m.at) else { continue };
                let Some(row) = self.mark_row(m, turn).map(|r| r.max(above)) else { continue };
                above = row;
                let marked = t.turns.iter().find(|turn| turn.uuid == m.target);
                let title = mark_title(m, &marked.map(turn_snippet).unwrap_or_default(), mode.name);
                self.lane.marks.push(LaneMark {
                    row,
                    target: m.target.clone(),
                    hidden: m.hidden,
                    forks: m.forks.len(),
                    bookmarked: m.bookmarked,
                    origin: m.origin.is_some(),
                    title,
                });
            }
        }
        self.place_ticks();
    }

    /// The row mark `m` on drawn turn `turn` sits on: a bookmark's (forked from too or not) is the message's top, where
    /// its flag draws; a fork's or fork origin's the divider row below the message, else the message's top. A mode-hidden
    /// mark after a drawn one on the same turn may come out above that one's divider: `place_lane` holds each mark at or
    /// below the one before, as `merge_ticks` needs its offsets ascending.
    fn mark_row(&self, m: &Mark, turn: usize) -> Option<usize> {
        // An orphan fork's `origin:head` heads the first turn under the same index, above the message's own row.
        let message = self.rows.iter().position(|r| r.turn == turn && matches!(r.kind, RowKind::Turn(_)));
        let first = message.or_else(|| self.rows.iter().position(|r| r.turn == turn))?;
        if m.bookmarked {
            return Some(first);
        }
        let id = self.rows.get(first)?.id.as_str();
        let divider = |kind: &str| {
            let key = format!("{kind}:{id}");
            self.rows.iter().skip(first).position(|r| r.key == key).map(|i| first + i)
        };
        // A hidden fork's chips are not drawn at the turn its tick borrows; an origin's divider is.
        let forks = (!m.forks.is_empty() && !m.hidden).then(|| divider("forks")).flatten();
        let origin = || m.origin.is_some().then(|| divider("origin")).flatten();
        Some(forks.or_else(origin).unwrap_or(first))
    }

    /// The strip laid out `h` tall; true when its ticks merge differently, which only a view run draws.
    pub(super) fn lane_sized(&mut self, h: f32) -> bool {
        if (self.lane.h - h).abs() <= MEASURE_SLOP {
            return false;
        }
        self.lane.h = h;
        self.place_ticks()
    }

    /// A row's measured height moved: the ticks are placed again on the next poll. True when the lane shows.
    pub(super) fn lane_moved(&mut self) -> bool {
        self.lane.moved = !self.lane.marks.is_empty();
        self.lane.moved
    }

    /// The ticks again after rows moved; true when they merge differently, which only a view run draws.
    pub(super) fn settle_lane(&mut self) -> bool {
        self.lane.moved && self.place_ticks()
    }

    /// Places the ticks by the height cache and sets each one's offset; true when the merges changed.
    fn place_ticks(&mut self) -> bool {
        self.lane.moved = false;
        let summed = self.heights.tops(&self.rows, self.turns(), self.version);
        let (tops, total) = (&summed.tops, summed.total);
        let h = self.lane.h;
        let at = |row: usize| {
            let top = tops.get(row).copied().unwrap_or_default();
            if total > size::ZERO { (top / total).clamp(size::ZERO, size::FILL) * h } else { size::ZERO }
        };
        let ys: Vec<f32> = self.lane.marks.iter().map(|m| at(m.row).min(h - LANE_TICK).max(size::ZERO)).collect();
        let groups = merge_ticks(&ys, MIN_GAP_PX);
        let ticks: Vec<LaneTick> = groups.into_iter().filter_map(|marks| Some(LaneTick { y: *ys.get(*marks.first()?)?, marks })).collect();
        let regrouped = ticks.len() != self.lane.ticks.len() || ticks.iter().zip(&self.lane.ticks).any(|(a, b)| a.marks != b.marks);
        self.lane.drops.resize_with(ticks.len(), || Live::new([size::ZERO; 2]));
        for (tick, drop) in ticks.iter().zip(&self.lane.drops) {
            drop.set([size::ZERO, tick.y]);
        }
        self.lane.ticks = ticks;
        regrouped
    }

    /// The mark ⌘] (`Next`) or ⌘[ (`Prev`) goes to (`jump_to_mark`) from where the view is: the drawn marks in order,
    /// wrapping.
    pub(super) fn step_mark(&mut self, dir: StepDir) -> Option<String> {
        let drawn: Vec<&LaneMark> = self.lane.marks.iter().filter(|m| !m.hidden).collect();
        let summed = self.heights.tops(&self.rows, self.turns(), self.version);
        let tops = &summed.tops;
        let marks: Vec<f32> = drawn.iter().map(|m| tops.get(m.row).copied().unwrap_or_default()).collect();
        let here = self.place();
        let top = here.and_then(|p| Some(tops.get(p.row)? + self.scroll.viewport()?[1] - p.y)).unwrap_or_default();
        let still = |at: Place| here.is_some_and(|h| h.row == at.row && (h.y - at.y).abs() <= STILL_PX);
        let last = self.step.and_then(|s| s.at.filter(|at| still(*at)).map(|_| LastStep { index: s.index, scroll_top: top }));
        let index = step_target(&marks, top, dir, last)?;
        let target = drawn.get(index)?.target.clone();
        self.step = Some(Step { index, at: None, seen: None });
        Some(target)
    }

    /// After a step's landing, each poll reads where the view is until two in a row agree: where the landing left it,
    /// which the next step checks for a move against. True once settled.
    pub(super) fn step_landed(&mut self) -> bool {
        let here = self.place();
        let Some(step) = self.step.as_mut().filter(|s| s.at.is_none()) else { return true };
        if here.is_some() && step.seen == here {
            step.at = here;
            return true;
        }
        step.seen = here;
        false
    }

    pub(super) fn step_waits(&self) -> bool {
        self.step.is_some_and(|s| s.at.is_none())
    }

    /// The first row the viewport shows and where Rune last laid it out.
    pub(super) fn place(&self) -> Option<Place> {
        let row = self.scroll.first_visible()?;
        Some(Place { row, y: self.heights.y(&self.rows.get(row)?.key)? })
    }
}
