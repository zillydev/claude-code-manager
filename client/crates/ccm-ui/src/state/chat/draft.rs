//! The box as a stored draft, its text and images: set by the app, edited by the user, stored after a pause, reloaded when another
//! window stores the same session's, and parked under its folder when a start screen is left unsent.

use ccm_domain::SessionId;
use ccm_domain::backend::composer::{StashAttachment, folder_key, session_key};
use ccm_domain::machines::queue::return_to_box;
use ccm_domain::machines::request::LockInput;

use super::super::State;
use super::super::moment::Moment;
use super::Attached;
use super::images::Saved;

impl State {
    /// Whether `id` has unsent composer text or attachments: live for the shown session (using any parked draft while
    /// a secret card holds the box), and stored otherwise.
    pub fn has_draft(&self, id: &SessionId) -> bool {
        if self.active.as_ref() == Some(id) {
            let text = self.chat.secret_box.draft(&self.chat.draft.text);
            !text.trim().is_empty() || self.box_has_images()
        } else {
            self.data.composer.has_draft(&session_key(id))
        }
    }

    /// The box holds `text` now, caret at its end; edits made by the app fire no `on_input_change`, so what that would
    /// update is updated here.
    pub(super) fn set_box(&mut self, text: String) {
        self.chat.draft.replace_text(text);
        self.chat.slash = None;
        self.box_edited();
    }

    /// The box's `on_input_change`: the user edited it, and what it holds is theirs now.
    pub fn composer_changed(&mut self) {
        if self.model_composed() {
            return;
        }
        self.chat.claimed.clear();
        self.chat.claimed_images.clear();
        self.chat.stash_hint = None;
        // Typing over a pop still waiting on its images calls it off: the entry stays stashed, the typing stays put.
        self.chat.pending_stash = None;
        self.box_edited();
        self.slash_follow();
    }

    /// The box's text changed: the draft is stored after a pause, the waiting card hears it, the line goes.
    pub(super) fn box_edited(&mut self) {
        self.chat.save = Some(Moment::new(()));
        self.lazy_edited();
        if let Some(key) = &self.chat.key {
            self.shared.keep_box(key);
        }
        if let Some(session) = self.active.clone() {
            let text = self.chat.draft.text.clone();
            if self.chat().is_some_and(|c| c.card().is_some()) {
                self.shared.lock_input(&session, &self.key, LockInput::BoxEdited { text });
            }
        }
    }

    /// What the box holds as its draft: while a card holds it, the parked text is the draft's, so a secret never is.
    fn box_draft(&self) -> Saved {
        Saved { text: self.chat.secret_box.draft(&self.chat.draft.text).to_owned(), attachments: self.box_attachments() }
    }

    /// The box's text and images, stored now under its key when they changed since last stored.
    pub(super) fn store_draft(&mut self) {
        self.chat.save = None;
        let Some(key) = self.chat.key.clone() else { return };
        let draft = self.box_draft();
        if draft != self.chat.saved {
            self.chat.saved = draft.clone();
            self.shared.store_draft(&key, draft.text, draft.attachments, &self.chat.attachments);
            self.data.composer = self.shared.composer_doc();
        }
    }

    /// The stored drafts changed (loaded, or written by another window): a box the user has not touched since it was
    /// last stored shows its session's stored draft. What was handed back to this box that it still held and another
    /// window's save left out goes back in and is stored again, so two boxes on one session never lose one.
    pub(in crate::state) fn composer_reloaded(&mut self) {
        let Some(key) = self.chat.key.clone() else { return };
        if self.chat.save.is_some() || self.chat.secret_box.holds() || self.box_draft() != self.chat.saved {
            return;
        }
        // A rekey earlier in this frame can save a draft after the window copied its catalog.
        let stored = Saved::of(&self.shared.composer_doc(), &key);
        if stored == self.chat.saved {
            return;
        }
        let lost: Vec<String> = self
            .chat
            .claimed
            .iter()
            .filter(|t| self.chat.saved.text.contains(t.as_str()) && !stored.text.contains(t.as_str()))
            .cloned()
            .collect();
        let mut images = stored.attachments.clone();
        let left_out = |a: &&StashAttachment| self.chat.saved.attachments.contains(a) && !stored.attachments.contains(a);
        images.extend(self.chat.claimed_images.iter().filter(left_out).cloned());
        let shown: Vec<Attached> =
            std::mem::take(&mut self.chat.attachments).into_iter().filter(|a| images.iter().any(|i| i.blob == a.blob)).collect();
        self.shared.keep_blobs(&self.shared.composer_machine(&key), &shown);
        // A change of images alone leaves the caret and selection where they are.
        let text = return_to_box(&stored.text, &lost);
        if text != self.chat.draft.text {
            self.chat.draft.replace_text(text);
        }
        self.chat.saved = stored;
        self.restore_images(images);
        self.store_draft();
    }

    /// The app quits or the window closes: the box's draft is stored before anything ends, an unsent start screen's
    /// under its folder, where the next `+` in that folder finds it.
    /// Texts handed back to this box and not yet in it go into the stored draft, as they do for any session no
    /// window shows.
    pub fn chat_closing(&mut self) {
        // What the backend said and no frame took in yet (a host's last prompts handed back) is folded first.
        self.shared.absorb();
        self.store_draft();
        self.keep_failed();
        self.park_fresh();
        self.shared.showing(&self.key, None);
        self.shared.chat_absorbed();
    }

    /// A new session is left: unsent, its draft goes back under its folder's key, after what
    /// another parked there; sent, its texts go there only once its CLI turned out never to take a prompt, now or when
    /// that is known (`Shared::chat_absorbed`).
    pub(super) fn park_fresh(&mut self) {
        let Some(fresh) = self.chat.fresh.take() else { return };
        if fresh.sent {
            return self.shared.park_unborn(&fresh.session);
        }
        let (from, to) = (session_key(&fresh.session), folder_key(&fresh.cwd));
        self.shared.abandoned(&self.key, &fresh.session);
        self.shared.park_draft(&from, &to);
    }
}
