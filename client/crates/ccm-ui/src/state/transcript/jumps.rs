//! The ways to a message the transcript does not draw where the reader is: ⌘]/⌘[ and a lane tick's press, the
//! banner a missed jump leaves (back to Default for a message the mode hides; `Show this branch` for one a rewind
//! left behind), and `Back to current branch` from a branch view.

use ccm_domain::appearance::default_mode;
use ccm_domain::machines::focus::escape::KeyFocus;
use ccm_domain::marks::StepDir;

use crate::state::State;

impl State {
    /// ⌘] (`Next`) or ⌘[ (`Prev`): the next or previous drawn mark, wrapping; false (the key goes on) while a text
    /// field has focus or the lane does not show.
    pub fn step_mark(&mut self, dir: StepDir) -> bool {
        if !matches!(self.focus, KeyFocus::Body | KeyFocus::Transcript) || self.transcript.lane().is_empty() {
            return false;
        }
        let Some(target) = self.transcript.step_mark(dir) else { return false };
        self.jump_to_mark(target);
        true
    }

    /// A lane tick's press: the row its mark sits on, or its message's banner when the mode hides it.
    pub fn jump_to_mark(&mut self, target: String) {
        self.transcript.jump_to_mark(target);
        self.shared.wake(&self.key);
    }

    /// `Show in Default mode`: this window's mode back to Default, then the jump that missed again.
    pub fn show_in_default(&mut self) {
        let Some(message) = self.transcript.miss().map(|m| m.message.clone()) else { return };
        self.set_mode(default_mode().id);
        self.jump_to(message);
    }

    /// `Show this branch`: the session again at the rewound branch through the missed message, landing on it.
    pub fn show_branch(&mut self) {
        let Some(message) = self.transcript.miss().map(|m| m.message.clone()) else { return };
        self.open_transcript_at(Some(message.clone()));
        self.jump_to(message);
    }

    /// `Back to current branch`: the session again at its file's tip.
    pub fn back_to_current(&mut self) {
        self.open_transcript_at(None);
    }

    pub fn dismiss_miss(&mut self) {
        self.transcript.miss = None;
    }
}
