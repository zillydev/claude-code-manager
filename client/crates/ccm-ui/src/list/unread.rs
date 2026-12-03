//! What reads as unread: a session whose last turn is newer than the last turn any window showed of it. When the list
//! first loads, every session counts as seen at its last turn, so only a turn that lands while the app runs is unread;
//! a session discovered later has no view and is never unread until a window shows it, as the status file says.

use std::collections::BTreeMap;

use ccm_domain::{SessionId, SessionRow};

use super::filter::last_turn_ms;

/// Per session, the last turn a window showed (or the first load counted as seen).
pub type Viewed = BTreeMap<SessionId, i64>;

/// The first load's `Viewed`: every row at its last turn.
pub fn seed(rows: &[SessionRow]) -> Viewed {
    rows.iter().map(|r| (r.id.clone(), last_turn_ms(r))).collect()
}

/// Whether `row` reads as unread, given the last turn a window showed of it; one never shown never is.
pub fn is_unread(row: &SessionRow, viewed: Option<i64>) -> bool {
    viewed.is_some_and(|seen| last_turn_ms(row) > seen)
}
