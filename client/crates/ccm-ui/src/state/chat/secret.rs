//! The box while a card with a secret question waits (`machines::request::SecretBox`): Rune's secure field masks the
//! one question's answer and keeps no undo, copy or IME text of it; the draft is parked until the card is gone.

use ccm_domain::machines::request::{BoxSet, OnScreen, takes_secret};

use crate::state::State;

impl State {
    /// The head card or its part changed: the box follows the question on screen.
    pub(super) fn sync_secret_box(&mut self) {
        let head = self.chat().and_then(|c| c.lock.head()).map(|(card, s)| (card.id.clone(), s.part, takes_secret(card, s)));
        let on = head.as_ref().map(|(card, part, secret)| OnScreen { card, part: *part, secret: *secret });
        let set = self.chat.secret_box.follow(on, &self.chat.draft.text);
        self.set_secret_box(set);
    }

    /// The session is left: any secret is wiped and the parked draft comes back to be stored.
    pub(super) fn leave_secret(&mut self) {
        let set = self.chat.secret_box.leave(&self.chat.draft.text);
        self.set_secret_box(set);
    }

    fn set_secret_box(&mut self, set: Option<BoxSet>) {
        let Some(BoxSet { text, secure }) = set else { return };
        // A secure field's replace zeroes the secret it drops, so the text goes in before the mask comes off.
        self.chat.draft.replace_text(text);
        self.chat.draft.set_secure(secure);
        self.store_draft();
    }
}
