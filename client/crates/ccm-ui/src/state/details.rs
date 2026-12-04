//! The Details popover's `copy resume`: the resume command on the clipboard, and `copied ✓` in its place for a moment.

use rune::Tx;

use super::moment::{self, Moment};
use super::{State, resume_command};
use crate::tokens::transcript::delay;

impl State {
    /// Copies the open session's resume command.
    pub fn copy_resume(&mut self, tx: &mut Tx) {
        let Some(r) = self.active() else { return };
        tx.copy(resume_command(r.provider, &r.id));
        self.copied = Some(Moment::new(()));
        self.shared.wake(&self.key);
    }

    /// `copy resume` says `copied ✓` now.
    pub fn resume_copied(&self) -> bool {
        self.copied.is_some()
    }

    /// Ends the `copied ✓` once its moment passes; true when it ended.
    pub(super) fn flush_copied(&mut self, now: f64, tx: &mut Tx) -> bool {
        moment::flush(&mut self.copied, delay::COPIED, now, tx)
    }
}
