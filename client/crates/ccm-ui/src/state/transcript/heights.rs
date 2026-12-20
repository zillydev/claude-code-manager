//! The transcript's own height cache, since the virtual list reports no tops for rows it has not built: each row's
//! measured height (the row's layout, gap included) once it has been built, a per-kind estimate before that. Tick and
//! ruler fractions come from it, the ruler's when the rows are built again. A session's cache goes with its view; a
//! width or mode change keeps the last measures, as Rune's own list does, until each row is built again and re-measured.
//! The tops are summed again only when the rows or a measure change, and a row's estimate only when its content does,
//! so scrolling into unmeasured rows re-adds heights without reading their turns again.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use ccm_domain::backend::transcript::{Block, Turn, TurnKind};

use super::rows::{Row, RowKind};
use crate::tokens::size;
use crate::tokens::transcript::{MEASURE_SLOP, estimate};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heights {
    measured: HashMap<String, f32>,
    /// Where each row was last laid out, in window points.
    ys: HashMap<String, f32>,
    /// Bumps whenever a measured height moves.
    moves: u64,
    /// Each row's estimate, by its key, at the row revision it was read at.
    guesses: RefCell<HashMap<String, (u64, f32)>>,
    /// The last tops summed, for the rows' version and `moves` they were summed at.
    summed: RefCell<Option<(u64, u64, Rc<Tops>)>>,
}

/// Each row's top in content space (from the first row's), and the rows' total height.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tops {
    pub tops: Vec<f32>,
    pub total: f32,
}

impl Heights {
    /// The row keyed `key` laid out at `rect`; true when that moved its height.
    pub fn measured(&mut self, key: &str, rect: [f32; 4]) -> bool {
        let [_, y, _, h] = rect;
        match self.ys.get_mut(key) {
            Some(old) => *old = y,
            None => _ = self.ys.insert(key.to_owned(), y),
        }
        let moved = match self.measured.get_mut(key) {
            Some(old) if (*old - h).abs() <= MEASURE_SLOP => false,
            Some(old) => {
                *old = h;
                true
            }
            None => {
                self.measured.insert(key.to_owned(), h);
                true
            }
        };
        self.moves += u64::from(moved);
        moved
    }

    /// Row `from` is drawn as `to` now: its measured height carries over unless `to` was measured itself.
    pub fn hand_over(&mut self, from: &str, to: &str) {
        if let Some(h) = self.measured.get(from).copied()
            && !self.measured.contains_key(to)
        {
            self.measured.insert(to.to_owned(), h);
            self.moves += 1;
        }
    }

    /// Where row `key` was last laid out, in window points.
    pub fn y(&self, key: &str) -> Option<f32> {
        self.ys.get(key).copied()
    }

    /// A row's unmeasured height estimate, cached at its row revision and rounded to whole points like Rune's
    /// `virtual_row_estimates`.
    pub fn estimate(&self, row: &Row, turn: Option<&Turn>) -> f32 {
        let mut guesses = self.guesses.borrow_mut();
        match guesses.get(&row.key) {
            Some(&(rev, h)) if rev == row.rev => h,
            _ => {
                let h = guess(row, turn).round().max(1.0);
                guesses.insert(row.key.clone(), (row.rev, h));
                h
            }
        }
    }

    /// A row's height: measured, else estimated from its turn.
    pub fn height(&self, row: &Row, turn: Option<&Turn>) -> f32 {
        if let Some(&h) = self.measured.get(&row.key) {
            return h;
        }
        self.estimate(row, turn)
    }

    /// The tops of `rows` (and `total` including any `tail` live rows, at list version `version`), summed again only
    /// when they or a measure changed.
    pub fn tops(&self, rows: &[Row], tail: &[Row], turns: &[Turn], version: u64) -> Rc<Tops> {
        if let Some((v, m, tops)) = self.summed.borrow().as_ref()
            && (*v, *m) == (version, self.moves)
        {
            return Rc::clone(tops);
        }
        let mut tops = Vec::with_capacity(rows.len());
        let mut at = size::ZERO;
        for row in rows {
            tops.push(at);
            at += self.height(row, turns.get(row.turn));
        }
        for row in tail {
            at += self.height(row, None);
        }
        let summed = Rc::new(Tops { tops, total: at });
        *self.summed.borrow_mut() = Some((version, self.moves, Rc::clone(&summed)));
        summed
    }
}

fn guess(row: &Row, turn: Option<&Turn>) -> f32 {
    let tr = match &row.kind {
        RowKind::Turn(tr) => tr,
        RowKind::Live(_) => return estimate::ASSISTANT,
        RowKind::Forks(_) | RowKind::Origin { .. } => return estimate::DIVIDER,
    };
    match turn.map(|t| &t.kind) {
        Some(TurnKind::User { text, .. }) => estimate::USER + estimate::lines(wrapped_lines(text, true).saturating_sub(1)),
        Some(TurnKind::Assistant { blocks, .. }) => {
            let units: usize = tr
                .blocks
                .iter()
                .filter_map(|&at| blocks.get(at))
                .map(|b| if let Block::Text { text } = b { wrapped_lines(text, false) } else { 1 })
                .sum();
            let lines = units + usize::from(tr.footer().is_some());
            estimate::ASSISTANT.max(estimate::ASSISTANT_HEAD + estimate::lines(lines))
        }
        Some(TurnKind::Compaction { summary: Some(_), .. }) => estimate::DIVIDER + estimate::BOX,
        Some(TurnKind::Compaction { .. }) => estimate::DIVIDER,
        Some(TurnKind::Bash { .. } | TurnKind::TaskNotification { .. }) => estimate::BOX,
        _ => estimate::ASSISTANT,
    }
}

/// Conservative lower bound on rendered lines of `text`, counting blank lines only for plain text.
fn wrapped_lines(text: &str, keep_blank: bool) -> usize {
    let lines: usize =
        text.split('\n').filter(|l| keep_blank || !l.trim().is_empty()).map(|l| (l.len() / estimate::WRAP_CHARS).max(1)).sum();
    lines.max(1)
}
