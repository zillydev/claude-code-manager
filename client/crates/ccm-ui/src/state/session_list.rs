//! The session list's scroll: how far it is scrolled, as its viewport reports each frame, and the open session's row
//! it owes a reveal. Rune's virtual rows keep the reader's first row in place when rows land or move above it, even at
//! the very top; a browser's scroll anchoring (`overflow-anchor`) holds only off the top, so a session that rises to
//! the head of a list read from its top shows there rather than pushing the list down. A session this window comes to
//! show (a new one once the list holds it, one opened from a badge, a bookmark or Find) is scrolled just into view the
//! first frame the Sessions tab lists it, as the Tauri sidebar keeps its active row in view.

use ccm_domain::SessionId;
use rune::{Live, Tx};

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

    /// Scrolls the shown session's row just into view once the Sessions tab lists it; a session the filters leave out
    /// owes nothing, and one not listed yet (just created) waits for the list.
    pub(super) fn reveal_shown(&mut self, tx: &mut Tx) {
        let Some(id) = &self.list_scroll.reveal else { return };
        if self.sidebar.collapsed || self.sidebar.tab != Tab::Sessions {
            return;
        }
        if self.visible().any(|r| r.id == *id) {
            tx.scroll_into_view_in(LIST, row_key(id));
        } else if self.data.row(id).is_none() {
            return;
        }
        self.list_scroll.reveal = None;
    }
}
