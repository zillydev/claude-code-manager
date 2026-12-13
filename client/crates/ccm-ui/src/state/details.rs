//! The Details popover's `copy`: puts the open session's bare id on the clipboard and says `copied ✓` in its place for
//! a moment.

use rune::Tx;

use super::State;
use super::moment::{self, Moment};
use crate::tokens::transcript::delay;

impl State {
    /// Copies the open session's id.
    pub fn copy_session_id(&mut self, tx: &mut Tx) {
        let Some(r) = self.active() else { return };
        tx.copy(r.id.to_string());
        self.copied = Some(Moment::new(()));
        self.shared.wake(&self.key);
    }

    /// The session id's `copy` says `copied ✓` now.
    pub fn session_id_copied(&self) -> bool {
        self.copied.is_some()
    }

    /// Ends the `copied ✓` once its moment passes; true when it ended.
    pub(super) fn flush_copied(&mut self, now: f64, tx: &mut Tx) -> bool {
        moment::flush(&mut self.copied, delay::COPIED, now, tx)
    }
}
