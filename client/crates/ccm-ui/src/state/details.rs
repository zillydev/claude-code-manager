//! The open session's `copy` buttons: the Details popover's puts its bare id on the clipboard, the fork banner's its
//! resume command, and the one pressed says `copied ✓` in its place for a moment.

use rune::Tx;

use super::moment::{self, Moment};
use super::{State, resume_command};
use crate::tokens::transcript::delay;

/// What the last `copy` put on the clipboard, so only its own button says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Copied {
    SessionId,
    Resume,
}

impl State {
    /// Copies the open session's id.
    pub fn copy_session_id(&mut self, tx: &mut Tx) {
        let Some(r) = self.active() else { return };
        let id = r.id.to_string();
        self.copy(Copied::SessionId, id, tx);
    }

    /// Copies the open session's resume command.
    pub fn copy_resume(&mut self, tx: &mut Tx) {
        let Some(r) = self.active() else { return };
        let command = resume_command(r.provider, &r.id);
        self.copy(Copied::Resume, command, tx);
    }

    fn copy(&mut self, what: Copied, says: String, tx: &mut Tx) {
        tx.copy(says);
        self.copied = Some(Moment::new(what));
        self.shared.wake(&self.key);
    }

    /// `what`'s `copy` says `copied ✓` now.
    pub fn copied(&self, what: Copied) -> bool {
        self.copied.as_ref().is_some_and(|m| m.what == what)
    }

    /// Ends the `copied ✓` once its moment passes; true when it ended.
    pub(super) fn flush_copied(&mut self, now: f64, tx: &mut Tx) -> bool {
        moment::flush(&mut self.copied, delay::COPIED, now, tx)
    }
}
