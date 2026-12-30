//! Unsaved text holds up a close, a quit and an update restart until its window saved or dropped it. One window asks at
//! a time, and what it held up is asked again once it is done, so several windows with drafts ask in turn.

use ccm_domain::WindowKey;
use rune::Tx;

use super::shared::WindowEvent;
use crate::WindowShell;

/// What waits for a window's drafts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Leaving {
    Close,
    Quit,
    /// The update restart the window keyed so asked for.
    Restart(WindowKey),
}

impl WindowShell {
    /// Whether some window still holds a draft, which is then asked about: this window's own first.
    pub(crate) fn held_by_drafts(&mut self, leaving: Leaving) -> bool {
        self.shared.set_drafts(&self.key, self.body.controller().has_drafts());
        let Some(owner) = self.shared.draft_window(&self.key) else { return false };
        if owner == self.key {
            self.body.controller_mut().resolve_drafts(leaving);
        } else {
            self.shared.deliver(&owner, WindowEvent::ResolveDrafts(leaving));
        }
        self.shared.focus(&owner);
        true
    }

    /// Goes on with what this window's drafts held up.
    pub(crate) fn leave(&mut self, leaving: Leaving, tx: &mut Tx) {
        match leaving {
            Leaving::Close => tx.close_window(),
            Leaving::Quit => {
                if !self.held_by_drafts(Leaving::Quit) && self.may_quit(&self.shared.remote_labels()) {
                    tx.quit();
                }
            }
            Leaving::Restart(asked) => self.shared.deliver(&asked, WindowEvent::RestartForUpdate),
        }
    }

    /// The update notice's Restart.
    pub fn restart_for_update(&mut self, tx: &mut Tx) {
        if !self.held_by_drafts(Leaving::Restart(self.key.clone())) {
            self.session_mut().restart_for_update(tx);
        }
    }
}
