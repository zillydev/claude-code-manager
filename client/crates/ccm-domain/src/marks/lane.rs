//! Placing ticks on the lane and stepping between them (`⌘]` / `⌘[`), in logical pixels.

/// The lane's width.
pub const LANE_PX: f32 = 12.0;
/// A tick's height.
pub const TICK_PX: f32 = 10.0;
/// Ticks whose tops sit closer than this merge into one counted tick.
pub const MIN_GAP_PX: f32 = 12.0;
/// A mark this close to the view's top counts as already reached, so a step moves past it.
const REACHED_PX: f32 = 4.0;
/// A view that moved no more than this since the last step has not moved (the last mark could not scroll to the top).
pub const STILL_PX: f32 = 2.0;

/// Groups of indexes into `tops` (ascending) whose ticks sit closer than `min_gap`; a run of close ticks chains into
/// one group however long it is.
pub fn merge_ticks(tops: &[f32], min_gap: f32) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, &top) in tops.iter().enumerate() {
        match groups.last_mut() {
            Some(group) if top - tops[i - 1] < min_gap => group.push(i),
            _ => groups.push(vec![i]),
        }
    }
    groups
}

/// Which way a stepping key goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StepDir {
    /// `⌘]`: the next mark down.
    Next,
    /// `⌘[`: the previous mark up.
    Prev,
}

/// The mark the last step went to, and where the view was after it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LastStep {
    pub index: usize,
    pub scroll_top: f32,
}

/// The mark a stepping key goes to: the nearest whose top is more than 4 px below (or above) the view's top,
/// wrapping. When the view has not moved since the last step (a mark near the end can't reach the top), it carries
/// on from that step instead, or it would return the same mark forever.
pub fn step_target(tops: &[f32], scroll_top: f32, dir: StepDir, last: Option<LastStep>) -> Option<usize> {
    let n = tops.len();
    if n == 0 {
        return None;
    }
    if let Some(last) = last.filter(|l| l.index < n && (scroll_top - l.scroll_top).abs() <= STILL_PX) {
        return Some(match dir {
            StepDir::Next => (last.index + 1) % n,
            StepDir::Prev => (last.index + n - 1) % n,
        });
    }
    Some(match dir {
        StepDir::Next => tops.iter().position(|&t| t > scroll_top + REACHED_PX).unwrap_or(0),
        StepDir::Prev => tops.iter().rposition(|&t| t < scroll_top - REACHED_PX).unwrap_or(n - 1),
    })
}

/// Where a tick sits on the lane, as a fraction of its height: the element's top over the content's height, clamped.
pub fn tick_fraction(element_top: f32, scroll_height: f32) -> f32 {
    if scroll_height <= 0.0 { 0.0 } else { (element_top / scroll_height).clamp(0.0, 1.0) }
}
