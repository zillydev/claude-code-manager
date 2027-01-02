//! The session list's scroll: its offset as the viewport reports it, the open session's row it owes a reveal, and the
//! shown rows held in place when Rune's first-shown anchor is itself the row that moves.

use std::collections::HashMap;

use ccm_domain::{SessionId, SessionRow};
use rune::{ElementInfo, Live, Tx};

use super::archive::{Entry, FOLD};
use super::{State, Tab};

/// The list's scroll viewport.
pub const LIST: &str = "session-rows";

/// Scrolled less than this, the list reads as at its top.
const AT_TOP: f32 = 0.5;

/// A session's row in the list.
pub fn row_key(id: &SessionId) -> String {
    format!("session:{id}")
}

pub struct ListScroll {
    /// The viewport's vertical offset, set from its scroll reports, which cannot change state.
    offset: Live<f32>,
    /// The session shown since the list last revealed it.
    reveal: Option<SessionId>,
    /// The list version the scroll last followed: a handler's relist lands before the poll that follows it.
    followed: u64,
    /// The listed order last followed: a relist that keeps it holds nothing, so a fling under a row's new facts runs on.
    order: Vec<SessionId>,
}

impl Default for ListScroll {
    fn default() -> ListScroll {
        ListScroll { offset: Live::new(0.0), reveal: None, followed: 0, order: Vec::new() }
    }
}

impl ListScroll {
    /// What the viewport's scroll reports write to.
    pub fn offset(&self) -> Live<f32> {
        self.offset.clone()
    }

    /// Whether the list shows its first row's top, so rows landing above the reader show rather than hold them.
    pub fn at_top(&self) -> bool {
        self.offset.get() < AT_TOP
    }
}

impl State {
    /// `session` now shows here: its row is owed a reveal.
    pub(super) fn owe_reveal(&mut self, session: Option<SessionId>) {
        self.list_scroll.reveal = session;
    }

    /// The list's scroll after a reorder since it last followed one: the rows being read held where they are drawn, unless
    /// that leaves the shown session's owed row out of view, when the row is revealed instead.
    pub(super) fn follow_list(&mut self, tx: &mut Tx) {
        let relisted = self.list_scroll.followed != self.list_version && self.reordered();
        if self.sidebar.collapsed || self.sidebar.tab != Tab::Sessions {
            return;
        }
        let reveal = self.owed_reveal();
        let hold = relisted && !self.list_scroll.at_top();
        match (reveal, hold) {
            (Some(id), false) => tx.scroll_into_view_in(LIST, row_key(&id)),
            (reveal, true) => tx.read_elements(move |shell: &mut crate::WindowShell, elements, tx| {
                let s = shell.session_mut();
                let held = s.held_row(elements).filter(|&held| reveal.as_ref().is_none_or(|id| s.stays_in_view(elements, held, id)));
                match (held.and_then(|(place, at)| Some((s.entry_key(place)?, at))), reveal) {
                    (Some((key, at)), _) => tx.scroll_key_to(key, at),
                    (None, Some(id)) => tx.scroll_into_view_in(LIST, row_key(&id)),
                    (None, None) => {}
                }
            }),
            (None, false) => {}
        }
    }

    /// The list's line at `at` by its element's key.
    pub fn entry_key(&self, at: usize) -> Option<String> {
        Some(match self.entry(at)? {
            Entry::Session(r) => row_key(&r.id),
            Entry::Fold => FOLD.to_owned(),
        })
    }

    /// Every shown row with its place among the list's lines.
    fn placed(&self) -> impl Iterator<Item = (usize, &SessionRow)> {
        (0..self.entries_len()).filter_map(|at| match self.entry(at)? {
            Entry::Session(r) => Some((at, r)),
            Entry::Fold => None,
        })
    }

    /// Whether the listed order moved since the scroll last followed it.
    fn reordered(&mut self) -> bool {
        self.list_scroll.followed = self.list_version;
        let order: Vec<SessionId> = self.visible().map(|r| r.id.clone()).collect();
        order != std::mem::replace(&mut self.list_scroll.order, order.clone())
    }

    /// The shown session's row (an attached worker's owner's) once the Sessions tab lists it; a session the filters leave out owes nothing, and one not
    /// listed yet (just created) waits for the list.
    fn owed_reveal(&mut self) -> Option<SessionId> {
        let id = self.list_scroll.reveal.as_ref()?;
        let row = self.row_for(id);
        let listed = self.visible().any(|r| r.id == row);
        if !listed && self.data.row(id).is_none() {
            return None;
        }
        self.list_scroll.reveal = None;
        listed.then_some(row)
    }

    /// The row to hold where it was drawn, and its offset from the viewport's top: an animated reorder skips Rune's own
    /// anchor, so a run of shown rows is held even when it starts at the first shown row.
    fn held_row(&self, drawn: &[ElementInfo]) -> Option<(usize, f32)> {
        let [left, top, w, h] = drawn.iter().find(|e| !e.exiting && e.key.as_deref() == Some(LIST))?.rect;
        let mut rows: Vec<(&str, f32, f32)> = drawn
            .iter()
            .filter(|e| !e.exiting && e.rect[0] >= left && e.rect[0] < left + w)
            .filter_map(|e| Some((e.key.as_deref()?.strip_prefix(ROW)?, e.rect[1], e.rect[3])))
            .collect();
        rows.sort_by(|a, b| a.1.total_cmp(&b.1));
        rows.dedup_by(|a, b| a.0 == b.0);
        let at: HashMap<&str, usize> = self.placed().map(|(at, r)| (r.id.as_str(), at)).collect();
        let listed: Vec<(usize, f32, bool)> =
            rows.iter().filter_map(|&(id, y, rh)| Some((*at.get(id)?, y - top, y + rh > top && y < top + h))).collect();
        let places: Vec<(usize, bool)> = listed.iter().map(|&(place, _, shown)| (place, shown)).collect();
        let &(place, y, _) = listed.get(held_index(&places)?)?;
        Some((place, y))
    }

    /// Whether `id`'s row lies whole in view once the row at `place` is held `at` below the viewport's top, from the
    /// drawn heights of the rows between them; a row not drawn yet counts as out of view.
    fn stays_in_view(&self, drawn: &[ElementInfo], (place, at): (usize, f32), id: &SessionId) -> bool {
        let Some((opened, _)) = self.placed().find(|(_, r)| r.id == *id) else { return false };
        let live = |key: &str| drawn.iter().find(|e| !e.exiting && e.key.as_deref() == Some(key)).map(|e| e.rect);
        let height = |p: usize| live(&self.entry_key(p)?).map(|r| r[3]);
        let span: Option<f32> = (place.min(opened)..place.max(opened)).map(height).sum();
        let (Some(span), Some(rh), Some([_, _, _, h])) = (span, height(opened), live(LIST)) else { return false };
        let y = if opened >= place { at + span } else { at - span };
        y >= -0.5 && y + rh <= h + 0.5
    }
}

const ROW: &str = "session:";

/// Of the mounted rows in drawn order (new place, shown), the first shown row of the run still together in the new
/// order with the most shown rows (off-screen rows join runs and break ties); a lone first shown row holds nothing.
fn held_index(rows: &[(usize, bool)]) -> Option<usize> {
    let mut runs: Vec<(usize, usize, Option<usize>)> = Vec::new();
    let mut ends: HashMap<usize, usize> = HashMap::new();
    for (i, &(place, shown)) in rows.iter().enumerate() {
        let run = match place.checked_sub(1).and_then(|before| ends.remove(&before)) {
            Some(run) => run,
            None => {
                runs.push((0, 0, None));
                runs.len() - 1
            }
        };
        if let Some((seen, len, first)) = runs.get_mut(run) {
            *seen += usize::from(shown);
            *len += 1;
            *first = first.or(shown.then_some(i));
        }
        ends.insert(place, run);
    }
    let best = runs.iter().filter_map(|&(seen, len, first)| Some((seen, len, first?))).max_by(|a, b| (a.0, a.1, b.2).cmp(&(b.0, b.1, a.2)));
    let (seen, _, first) = best?;
    let first_shown = rows.iter().position(|r| r.1)?;
    (seen >= 2 || first != first_shown).then_some(first)
}

#[cfg(test)]
mod tests {
    use super::held_index as held;

    #[test]
    fn the_first_shown_row_risen_away_leaves_its_neighbours_held() {
        assert_eq!(held(&[(10, false), (0, true), (11, true), (12, true), (13, true)]), Some(2));
        assert_eq!(held(&[(10, false), (0, true), (11, true)]), Some(2), "the row above the view joins its old neighbour");
        assert_eq!(held(&[(0, true), (11, true), (12, true)]), Some(1));
    }

    #[test]
    fn rows_that_shift_together_hold_their_first_shown_row() {
        assert_eq!(held(&[(10, false), (11, true), (12, true), (13, true)]), Some(1), "a row landed above");
        assert_eq!(held(&[(8, false), (9, true), (10, true)]), Some(1), "a row left above");
        assert_eq!(held(&[(30, false), (4, true), (5, true), (6, true)]), Some(1), "a row above settled below");
        assert_eq!(held(&[(5, true), (6, true), (0, true), (7, true)]), Some(0), "a row left from between its neighbours");
        assert_eq!(held(&[(3, true), (4, true), (9, true), (10, true)]), Some(0), "rows landed in between: the first run wins the tie");
        assert_eq!(held(&[(4, true), (2, true), (7, true)]), None, "a reshuffle holds nothing");
        assert_eq!(held(&[]), None, "every shown row gone");
        assert_eq!(held(&[(3, false), (4, false)]), None, "no row shown");
    }

    #[test]
    fn the_run_with_the_most_rows_shown_wins() {
        assert_eq!(held(&[(1, true), (2, true), (9, true), (5, true), (6, true), (7, true)]), Some(3));
        assert_eq!(held(&[(4, false), (5, false), (6, false), (0, true), (20, true)]), None, "a run off screen holds nothing");
        let peeking = [(1, false), (2, true), (3, true), (4, true), (6, true), (7, false), (8, false), (9, false), (10, false)];
        assert_eq!(held(&peeking), Some(1), "rows shown outvote rows mounted off screen");
        let promoted = [(0, false), (1, false), (2, false), (3, true), (20, true), (21, true)];
        assert_eq!(held(&promoted), Some(4), "two rows shown beat one shown with three off screen");
    }
}
