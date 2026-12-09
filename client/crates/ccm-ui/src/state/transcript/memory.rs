//! Where each session was last scrolled in this window: the row at the top of the view and how far below the viewport's
//! top it sits, saved as a view closes and restored when the session's transcript draws again. A session left at its
//! bottom has none, so it opens pinned there. The least recently saved go past the cap.

use std::collections::{HashMap, VecDeque};

use ccm_domain::SessionId;

use super::Land;

/// How many sessions' positions a window remembers.
pub const CAP: usize = 300;

#[derive(Default)]
pub struct Memory {
    at: HashMap<SessionId, Land>,
    /// Oldest save first.
    order: VecDeque<SessionId>,
}

impl Memory {
    /// Remembers `land` for `session`, or forgets it when `None` (the view was at the bottom).
    pub fn save(&mut self, session: &SessionId, land: Option<Land>) {
        self.order.retain(|s| s != session);
        let Some(land) = land else {
            self.at.remove(session);
            return;
        };
        self.at.insert(session.clone(), land);
        self.order.push_back(session.clone());
        while self.order.len() > CAP {
            if let Some(old) = self.order.pop_front() {
                self.at.remove(&old);
            }
        }
    }

    pub fn get(&self, session: &SessionId) -> Option<Land> {
        self.at.get(session).cloned()
    }
}
