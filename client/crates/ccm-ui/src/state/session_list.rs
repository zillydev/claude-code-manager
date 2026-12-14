//! The session list's scroll: its offset as the viewport reports it, the open session's row it owes a reveal, and the
//! shown rows held in place when Rune's first-shown anchor is itself the row that moves.

use std::collections::HashMap;

use ccm_domain::SessionId;
use rune::{ElementInfo, Live, Tx};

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
}

impl Default for ListScroll {
    fn default() -> ListScroll {
        ListScroll { offset: Live::new(0.0), reveal: None }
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

    /// The list's scroll after a frame's relist from `drawn`: the shown session's row revealed if owed, else the rows
    /// being read held where they are drawn.
    pub(super) fn follow_list(&mut self, drawn: u64, tx: &mut Tx) {
        if self.sidebar.collapsed || self.sidebar.tab != Tab::Sessions {
            return;
        }
        if self.reveal_shown(tx) || drawn == self.list_version() || self.list_scroll.at_top() {
            return;
        }
        tx.read_elements(|s: &mut State, elements, tx| {
            if let Some((key, at)) = s.held_row(elements) {
                tx.scroll_key_to(key, at);
            }
        });
    }

    /// Scrolls the shown session's row just into view once the Sessions tab lists it, and says whether it did; a
    /// session the filters leave out owes nothing, and one not listed yet (just created) waits for the list.
    fn reveal_shown(&mut self, tx: &mut Tx) -> bool {
        let Some(id) = &self.list_scroll.reveal else { return false };
        let listed = self.visible().any(|r| r.id == *id);
        if listed {
            tx.scroll_into_view_in(LIST, row_key(id));
        } else if self.data.row(id).is_none() {
            return false;
        }
        self.list_scroll.reveal = None;
        listed
    }

    /// The row to hold where it was drawn, and its offset from the viewport's top, when Rune's own anchor (the first
    /// row shown that is still listed) would not hold the rows being read.
    fn held_row(&self, drawn: &[ElementInfo]) -> Option<(String, f32)> {
        let [left, top, w, h] = drawn.iter().find(|e| !e.exiting && e.key.as_deref() == Some(LIST))?.rect;
        let mut rows: Vec<(&str, f32, f32)> = drawn
            .iter()
            .filter(|e| !e.exiting && e.rect[0] >= left && e.rect[0] < left + w)
            .filter_map(|e| Some((e.key.as_deref()?.strip_prefix(ROW)?, e.rect[1], e.rect[3])))
            .collect();
        rows.sort_by(|a, b| a.1.total_cmp(&b.1));
        rows.dedup_by(|a, b| a.0 == b.0);
        let at: HashMap<&str, usize> = self.visible().enumerate().map(|(at, r)| (r.id.as_str(), at)).collect();
        let listed: Vec<(usize, f32, bool)> =
            rows.iter().filter_map(|&(id, y, rh)| Some((*at.get(id)?, y - top, y + rh > top && y < top + h))).collect();
        let places: Vec<(usize, bool)> = listed.iter().map(|&(place, _, shown)| (place, shown)).collect();
        let (place, y, _) = listed.get(held_index(&places)?)?;
        Some((row_key(&self.visible_row(*place)?.id), *y))
    }
}

const ROW: &str = "session:";

/// Of the mounted rows in drawn order (new place, shown), the first shown row of the run still together in the new
/// order with the most shown rows; off-screen rows join runs and break ties, so one row leaving splits nothing.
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
    let first_shown = rows.iter().position(|r| r.1)?;
    best.map(|(_, _, first)| first).filter(|&first| first != first_shown)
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
    fn rows_that_shift_together_leave_rune_its_own_anchor() {
        assert_eq!(held(&[(10, false), (11, true), (12, true), (13, true)]), None, "a row landed above");
        assert_eq!(held(&[(8, false), (9, true), (10, true)]), None, "a row left above");
        assert_eq!(held(&[(5, true), (6, true), (0, true), (7, true)]), None, "a row left from between its neighbours");
        assert_eq!(held(&[(3, true), (4, true), (9, true), (10, true)]), None, "rows landed in between: the first run wins the tie");
        assert_eq!(held(&[(4, true), (2, true), (7, true)]), None, "a reshuffle holds nothing better");
        assert_eq!(held(&[]), None, "every shown row gone");
        assert_eq!(held(&[(3, false), (4, false)]), None, "no row shown");
    }

    #[test]
    fn the_run_with_the_most_rows_shown_wins() {
        assert_eq!(held(&[(1, true), (2, true), (9, true), (5, true), (6, true), (7, true)]), Some(3));
        assert_eq!(held(&[(4, false), (5, false), (6, false), (0, true), (20, true)]), None, "a run off screen holds nothing");
        let peeking = [(1, false), (2, true), (3, true), (4, true), (6, true), (7, false), (8, false), (9, false), (10, false)];
        assert_eq!(held(&peeking), None, "rows shown outvote rows mounted off screen");
        let promoted = [(0, false), (1, false), (2, false), (3, true), (20, true), (21, true)];
        assert_eq!(held(&promoted), Some(4), "two rows shown beat one shown with three off screen");
    }
}
