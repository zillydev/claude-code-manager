//! The transcript's own height cache, since the virtual list reports no tops for rows it has not built: each row's
//! measured height (the row's layout, gap included) once it has been built, a geometry-based estimate before that
//! (shared with Rune's `virtual_row_estimates` so the scrollbar thumb, mark lane and find ruler agree). A session's
//! cache goes with its view; a width or mode change keeps the last measures, as Rune's own list does, until each row
//! is built again and re-measured. The tops are summed again only when the rows or a measure change, and a row's
//! estimate only when its content or layout metrics change.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use ccm_domain::appearance::{self, Height, Mode, SCROLL_PX};
use ccm_domain::backend::transcript::{Block, Turn, TurnKind};

use super::folds::Part;
use super::rows::{Gap, Row, RowKind, TurnRow};
use crate::tokens::transcript::{BUBBLE_MAX, INLINE_THUMB_MAX_H, MEASURE_SLOP, THUMB_MAX_H, diff_h, estimate, scroll_box};
use crate::tokens::{Theme, size};
use crate::transcript::cards::{Card, Input};

/// Layout and typography metrics used to estimate unmeasured row heights consistently between `Heights` and Rune's
/// `virtual_row_estimates`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EstimateMetrics {
    pub text_w: f32,
    pub prose_size: f32,
    pub prose_lh: f32,
    pub bubble_size: f32,
    pub bubble_lh: f32,
    pub mono_size: f32,
    pub mono_lh: f32,
    pub meta_lh: f32,
    pub row_gap: f32,
    pub divider_gap: f32,
    pub stacked_gap: f32,
    pub tucked_gap: f32,
    pub head_gap: f32,
    pub block_gap: f32,
    pub tool_gap: f32,
    pub bubble_x: f32,
    pub bubble_y: f32,
    pub row_y: f32,
    pub indent: f32,
    pub footer_gap: f32,
    pub mode: &'static Mode,
}

impl Default for EstimateMetrics {
    fn default() -> Self {
        let t = crate::tokens::theme(&ccm_domain::backend::Config::default(), false);
        Self::from_theme(&t, None, appearance::by_id("default"))
    }
}

impl EstimateMetrics {
    /// Metrics from theme `t`, reading column width `text_w` (quantized to 16 pt to avoid resize thrash), and `mode`.
    pub fn from_theme(t: &Theme, text_w: Option<f32>, mode: &'static Mode) -> Self {
        let c = t.chat();
        let f = &t.font.t;
        let raw_w = text_w.or(t.reading_w).unwrap_or(768.0).max(200.0);
        let text_w = (raw_w / 16.0).round() * 16.0;
        Self {
            text_w,
            prose_size: f.prose.size,
            prose_lh: f.prose.line_height,
            bubble_size: f.bubble.size,
            bubble_lh: f.bubble.line_height,
            mono_size: f.mono_body.size,
            mono_lh: f.mono_body.line_height,
            meta_lh: f.meta.line_height,
            row_gap: c.row,
            divider_gap: c.divider,
            stacked_gap: c.stacked,
            tucked_gap: c.tucked,
            head_gap: c.head,
            block_gap: c.block,
            tool_gap: c.tool,
            bubble_x: c.bubble_x,
            bubble_y: c.bubble_y,
            row_y: c.row_y,
            indent: c.indent,
            footer_gap: t.space.xs,
            mode,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heights {
    measured: HashMap<String, f32>,
    /// Where each row was last laid out, in window points.
    ys: HashMap<String, f32>,
    /// Bumps whenever a measured height moves.
    moves: u64,
    metrics: EstimateMetrics,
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
    /// Updates the layout/theme metrics used for unmeasured estimates; true when they changed.
    pub fn set_metrics(&mut self, metrics: EstimateMetrics) -> bool {
        if self.metrics == metrics {
            return false;
        }
        self.metrics = metrics;
        self.guesses.borrow_mut().clear();
        *self.summed.borrow_mut() = None;
        true
    }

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
                let h = guess(row, turn, &self.metrics).round().max(1.0);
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

/// Conservative cap on estimated lines per single block so pathological single turns stay bounded.
const BLOCK_MAX_LINES: f32 = 2_000.0;
/// Estimated height of a rendered Mermaid diagram block.
const MERMAID_H: f32 = 240.0;

fn gap_height(gap: Gap, m: &EstimateMetrics) -> f32 {
    match gap {
        Gap::None => 0.0,
        Gap::Row => m.row_gap,
        Gap::Divider => m.divider_gap,
        Gap::Stacked => m.stacked_gap,
        Gap::Tucked => m.tucked_gap,
    }
}

fn guess(row: &Row, turn: Option<&Turn>, m: &EstimateMetrics) -> f32 {
    let gap = gap_height(row.gap, m);
    let tr = match &row.kind {
        RowKind::Turn(tr) => tr,
        RowKind::Live(_) => return gap + m.meta_lh + m.head_gap + m.prose_lh,
        RowKind::Forks(_) | RowKind::Origin { .. } => return gap + m.meta_lh + 2.0 * m.row_y + 8.0,
    };
    let prose_w = (m.text_w - m.indent).max(160.0);
    let prose_cpl = (prose_w / (m.prose_size * 0.54)).max(20.0);
    let mono_cpl = (prose_w / (m.mono_size * 0.62)).max(20.0);
    let body = match turn.map(|t| &t.kind) {
        Some(TurnKind::User { text, .. }) => user_height(tr, text, m),
        Some(TurnKind::Assistant { blocks, .. }) => assistant_height(tr, blocks, prose_cpl, mono_cpl, m),
        Some(TurnKind::Compaction { summary: Some(s), .. }) => {
            let head = m.meta_lh + 16.0;
            let box_h = capped_lines(
                plain_wrapped_lines(s, prose_cpl),
                m.mode.compaction_summary.show != ccm_domain::appearance::SummaryFold::Hidden,
                m.mode.compaction_summary.height,
                SCROLL_PX.compaction_summary,
                tr.is_lifted(None, Part::Body),
                m.prose_lh,
                m,
            );
            head + box_h
        }
        Some(TurnKind::Compaction { .. }) => m.meta_lh + 16.0,
        Some(TurnKind::Bash { command, output, .. }) => {
            let cmd = m.meta_lh + m.head_gap + 2.0 * m.bubble_y + plain_wrapped_lines(command, mono_cpl) * m.mono_lh;
            let out = output.as_deref().map_or(0.0, |o| {
                let raw = plain_wrapped_lines(o, mono_cpl);
                m.head_gap + capped_height(raw, m.mode.shell_output, SCROLL_PX.shell_output, tr.is_lifted(None, Part::Body), m.mono_lh, m)
            });
            cmd + out
        }
        Some(TurnKind::TaskNotification { text, .. }) => {
            let head = m.mono_lh + 2.0 * m.row_y;
            if tr.is_open(None, Part::Body) { head + markdown_height(text, prose_cpl, mono_cpl, m) + 2.0 * m.bubble_y } else { head }
        }
        Some(TurnKind::Command { command, output, .. }) => {
            let head = m.meta_lh + m.head_gap + plain_wrapped_lines(command, prose_cpl) * m.bubble_lh + 2.0 * m.bubble_y;
            let out = output.as_deref().map_or(0.0, |o| m.head_gap + markdown_height(o, prose_cpl, mono_cpl, m));
            head + out
        }
        Some(TurnKind::PeerMessage { text, .. }) => {
            let head = m.meta_lh + 2.0 * m.row_y;
            if tr.is_open(None, Part::Body) { head + markdown_height(text, prose_cpl, mono_cpl, m) } else { head + m.prose_lh }
        }
        _ => estimate::ASSISTANT,
    };
    gap + body
}

fn user_height(tr: &TurnRow, text: &str, m: &EstimateMetrics) -> f32 {
    let head = m.meta_lh + m.head_gap;
    let bubble = if text.trim().is_empty() {
        0.0
    } else {
        let bubble_w = (m.text_w * BUBBLE_MAX - 2.0 * m.bubble_x).max(120.0);
        let cpl = (bubble_w / (m.bubble_size * 0.54)).max(16.0);
        2.0 * m.bubble_y + plain_wrapped_lines(text, cpl) * m.bubble_lh
    };
    let images = if tr.thumbs(None).next().is_some() { THUMB_MAX_H } else { 0.0 };
    head + bubble + images
}

fn assistant_height(tr: &TurnRow, blocks: &[Block], prose_cpl: f32, mono_cpl: f32, m: &EstimateMetrics) -> f32 {
    let mut h = m.meta_lh + m.head_gap;
    let mut prose_above: Option<bool> = None;
    for &at in &tr.blocks {
        let Some(block) = blocks.get(at) else { continue };
        let has_stamp = tr.block_time(at).is_some();
        h += if has_stamp {
            m.bubble_x + m.meta_lh + m.head_gap
        } else {
            match prose_above {
                None => 0.0,
                Some(true) => m.block_gap,
                Some(false) => m.tool_gap,
            }
        };
        prose_above = Some(!matches!(block, Block::ToolCall { .. }));
        h += match block {
            Block::Text { text } => markdown_height(text, prose_cpl, mono_cpl, m) + shots_height(tr, at),
            Block::Thinking { text, .. } => {
                if tr.is_open(Some(at), Part::Thinking) {
                    m.bubble_lh + markdown_height(text, prose_cpl, mono_cpl, m)
                } else {
                    m.bubble_lh + 2.0 * m.row_y
                }
            }
            Block::Narration { text } => markdown_height(text, prose_cpl, mono_cpl, m),
            Block::ToolCall { .. } => {
                tr.card(at).map_or(m.mono_lh + 2.0 * m.row_y, |card| card_height(tr, at, card, prose_cpl, mono_cpl, m))
            }
        };
    }
    if tr.footer().is_some() {
        h += m.footer_gap + m.meta_lh;
    }
    h.max(estimate::ASSISTANT)
}

fn shots_height(tr: &TurnRow, at: usize) -> f32 {
    tr.shots(at).map_or(0, |s| s.images.len() + s.inline.len()) as f32 * INLINE_THUMB_MAX_H
}

fn card_height(tr: &TurnRow, at: usize, card: &Card, prose_cpl: f32, mono_cpl: f32, m: &EstimateMetrics) -> f32 {
    if card.answer.is_some() {
        return m.meta_lh + m.head_gap + 2.0 * m.bubble_y + m.bubble_lh + shots_height(tr, at);
    }
    let head = m.mono_lh + 2.0 * m.row_y;
    let open_in = tr.is_open(Some(at), Part::Input);
    let open_out = tr.is_open(Some(at), Part::Output);
    let open_ch = card.changes.is_some() && tr.is_open(Some(at), Part::Changes);
    if !open_in && !open_out && !open_ch {
        return head;
    }
    let closed_row = m.meta_lh + 2.0 * m.row_y;
    let mut h = head;
    h += if open_in {
        let lifted = tr.is_lifted(Some(at), Part::Input);
        match &card.input {
            Input::Diff(d) => {
                let raw = diff_h(1, d.hunks.lines.len(), d.hunks.gaps.len(), m.mono_lh);
                cap_px(raw, m.mode.diffs.height, SCROLL_PX.diffs, lifted, m.mono_lh)
            }
            Input::Ask(lines) => lines.len().max(1) as f32 * (m.prose_lh * 3.0) + 2.0 * m.bubble_y,
            Input::Checklist(steps) => steps.len().max(1) as f32 * (m.prose_lh + 4.0) + 2.0 * m.bubble_y,
            Input::Prose(s) => {
                let raw = markdown_height(s, prose_cpl, mono_cpl, m) + 2.0 * m.bubble_y;
                cap_px(raw, m.mode.tool_input.height, SCROLL_PX.tool_input, lifted, m.prose_lh)
            }
            Input::Shell(_) | Input::Json(_) => {
                capped_height(card.input_lines.max(1) as f32, m.mode.tool_input.height, SCROLL_PX.tool_input, lifted, m.mono_lh, m)
            }
        }
    } else {
        closed_row
    };
    if card.output.is_some() {
        h += if open_out {
            let lifted = tr.is_lifted(Some(at), Part::Output);
            let text_h =
                capped_height(card.output_lines.max(1) as f32, m.mode.tool_output.height, SCROLL_PX.tool_output, lifted, m.mono_lh, m);
            let imgs = if tr.thumbs(Some(at)).next().is_some() { THUMB_MAX_H } else { 0.0 };
            text_h + imgs
        } else {
            closed_row
        };
    }
    if let Some(ch) = &card.changes {
        h += if open_ch {
            let lifted = tr.is_lifted(Some(at), Part::Changes);
            let lines: usize = ch.files.iter().map(|f| f.hunks.lines.len()).sum();
            let gaps: usize = ch.files.iter().map(|f| f.hunks.gaps.len()).sum();
            let raw = diff_h(ch.files.len(), lines, gaps, m.mono_lh);
            cap_px(raw, m.mode.diffs.height, SCROLL_PX.diffs, lifted, m.mono_lh)
        } else {
            closed_row
        };
    }
    h
}

fn capped_lines(lines: f32, open: bool, height: Height, scroll: u32, lifted: bool, lh: f32, m: &EstimateMetrics) -> f32 {
    if !open { 0.0 } else { capped_height(lines, height, scroll, lifted, lh, m) }
}

fn capped_height(lines: f32, height: Height, scroll: u32, lifted: bool, lh: f32, m: &EstimateMetrics) -> f32 {
    let raw = lines.min(BLOCK_MAX_LINES) * lh + 2.0 * m.bubble_y;
    cap_px(raw, height, scroll, lifted, lh)
}

fn cap_px(raw: f32, height: Height, scroll: u32, lifted: bool, lh: f32) -> f32 {
    if lifted {
        return raw;
    }
    match height {
        Height::Full => raw,
        Height::Scroll => raw.min(scroll_box(scroll)),
        Height::Clamp(n) => raw.min(n as f32 * lh + 28.0),
    }
}

fn plain_wrapped_lines(text: &str, cpl: f32) -> f32 {
    let mut lines = 0.0f32;
    for line in text.split('\n') {
        lines += ((line.len() as f32 / cpl).ceil()).max(1.0);
        if lines >= BLOCK_MAX_LINES {
            return BLOCK_MAX_LINES;
        }
    }
    lines.max(1.0)
}

fn markdown_height(text: &str, prose_cpl: f32, mono_cpl: f32, m: &EstimateMetrics) -> f32 {
    let mut h = 0.0f32;
    let mut lines_seen = 0.0f32;
    let mut in_fence = false;
    let mut in_mermaid = false;
    let mut blank = false;
    let mut started = false;
    for line in text.split('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            if in_fence {
                if started {
                    h += m.block_gap;
                }
                let lang = trimmed.trim_start_matches(['`', '~']).trim();
                in_mermaid = lang.eq_ignore_ascii_case("mermaid");
                h += if in_mermaid { MERMAID_H } else { 24.0 };
                started = true;
                blank = false;
            } else {
                in_mermaid = false;
            }
            continue;
        }
        if in_fence {
            if !in_mermaid {
                let n = (line.len() as f32 / mono_cpl).ceil().max(1.0);
                h += n * m.mono_lh;
                lines_seen += n;
            }
        } else if trimmed.is_empty() {
            blank = true;
        } else {
            if blank && started {
                h += m.block_gap;
            }
            blank = false;
            started = true;
            if trimmed.starts_with('#') && trimmed.trim_start_matches('#').starts_with(' ') {
                let n = (trimmed.len() as f32 / (prose_cpl * 0.8)).ceil().max(1.0);
                h += n * m.prose_lh * 1.35 + m.block_gap;
                lines_seen += n;
            } else if trimmed.starts_with('|') && trimmed.ends_with('|') {
                let is_sep = trimmed.bytes().all(|b| matches!(b, b'|' | b'-' | b':' | b' '));
                if !is_sep {
                    h += m.prose_lh + 10.0;
                    lines_seen += 1.0;
                }
            } else {
                let n = (trimmed.len() as f32 / prose_cpl).ceil().max(1.0);
                h += n * m.prose_lh;
                lines_seen += n;
            }
        }
        if lines_seen >= BLOCK_MAX_LINES {
            break;
        }
    }
    h.max(m.prose_lh)
}
