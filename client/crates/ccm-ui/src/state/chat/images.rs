//! The box's images: each attached one, and the stored draft's while their files are still read. What is not read yet
//! counts as part of the draft, so leaving, typing or stashing in between never drops it.

use std::collections::BTreeSet;

use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::composer::{ComposerDoc, StashAttachment};

use super::{Attached, Line};
use crate::chat::stash::{attachment_label, draft_missing_warning, draft_unread_warning};
use crate::state::State;
use crate::state::catalog::{Picture, blob_gone, stored};

/// What a box holds as its draft stores it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Saved {
    pub text: String,
    pub attachments: Vec<StashAttachment>,
}

impl Saved {
    pub fn of(doc: &ComposerDoc, key: &str) -> Saved {
        Saved { text: doc.draft(key).to_owned(), attachments: doc.draft_attachments(key).to_vec() }
    }
}

impl Attached {
    pub(super) fn stored(&self) -> StashAttachment {
        StashAttachment { blob: self.blob.clone(), name: self.name.clone(), media_type: self.image.media_type.clone(), bytes: self.bytes }
    }
}

impl State {
    /// The box holds an image, read or not.
    pub(super) fn box_has_images(&self) -> bool {
        !self.chat.attachments.is_empty() || !self.chat.restoring.is_empty()
    }

    /// Every image of the box's draft: the stored ones still to be read, then those attached.
    pub(super) fn box_attachments(&self) -> Vec<StashAttachment> {
        self.chat.restoring.iter().cloned().chain(self.chat.attachments.iter().map(Attached::stored)).collect()
    }

    /// `image` onto the box's attachments, its thumbnail asked of the transcript's image cache.
    pub(super) fn attach_image(&mut self, name: Option<String>, image: ImageAttachment) {
        let stored = stored(name, &image);
        let attached = self.attached(stored, image);
        self.chat.attachments.push(attached);
    }

    /// `image`, which `att` names, as the box shows it.
    pub(super) fn attached(&mut self, att: StashAttachment, image: ImageAttachment) -> Attached {
        let thumb = self.transcript.images.request(&image);
        Attached { name: att.name, bytes: att.bytes, blob: att.blob, image, thumb }
    }

    /// The box becomes the one under `key`, its stored draft in it.
    pub(super) fn show_draft(&mut self, key: String) {
        let saved = Saved::of(&self.shared.composer_doc(), &key);
        self.chat.key = Some(key);
        self.chat.draft.replace_text(saved.text.clone());
        self.chat.saved = saved.clone();
        self.restore_images(saved.attachments);
    }

    /// The box's images are `attachments` alone, each shown once all of them are read.
    pub(super) fn restore_images(&mut self, attachments: Vec<StashAttachment>) {
        self.chat.attachments.clear();
        self.chat.restoring = attachments;
        self.chat.restore_told = false;
        self.want_restoring(true);
        self.follow_restoring();
    }

    /// `retry` belongs to a showing alone: every answer calls `follow_restoring`, so asking again there would never end.
    fn want_restoring(&self, retry: bool) {
        let Some(key) = self.chat.key.as_ref().filter(|_| !self.chat.restoring.is_empty()) else { return };
        let blobs: BTreeSet<String> = self.chat.restoring.iter().map(|a| a.blob.clone()).collect();
        self.shared.want_stash_blobs(&self.shared.composer_machine(key), blobs, retry);
    }

    /// Puts the draft's images in the box, ahead of those attached since, once every read is answered. One gone from
    /// disk leaves the draft; one whose read may yet pass stays in it for the next showing.
    pub(in crate::state) fn follow_restoring(&mut self) {
        self.want_restoring(false);
        let Some(key) = self.chat.key.clone().filter(|_| !self.chat.restoring.is_empty()) else { return };
        let machine = self.shared.composer_machine(&key);
        let pictures: Vec<Option<Picture>> = self.chat.restoring.iter().map(|a| self.shared.stash_blob(&machine, &a.blob)).collect();
        if pictures.iter().any(|p| matches!(p, None | Some(Picture::Asked))) {
            return;
        }
        let (mut read, mut gone, mut unread, mut why_unread) = (Vec::new(), Vec::new(), Vec::new(), None);
        for (at, (att, picture)) in std::mem::take(&mut self.chat.restoring).into_iter().zip(pictures).enumerate() {
            let label = attachment_label(&att, at).0;
            match picture {
                Some(Picture::Read(image)) => read.push(self.attached(att, (*image).clone())),
                Some(Picture::Missing(why)) if !blob_gone(&why) => {
                    why_unread = why_unread.or(Some((label, why)));
                    unread.push(att);
                }
                _ => gone.push(label),
            }
        }
        self.chat.restoring = unread;
        self.chat.attachments.splice(0..0, read);
        let missing = (!gone.is_empty()).then(|| draft_missing_warning(&gone));
        let untold = why_unread.filter(|_| !std::mem::replace(&mut self.chat.restore_told, true));
        let warnings: Vec<String> = missing.into_iter().chain(untold.map(|(name, why)| draft_unread_warning(&name, &why))).collect();
        if !warnings.is_empty() {
            self.chat.line = Some(Line { text: warnings.join(" "), send_anyway: false });
        }
        // Gone images leave the stored draft, and ones still unread go ahead of the rest as they do here.
        if !(gone.is_empty() && self.chat.restoring.is_empty()) {
            self.store_draft();
        }
    }
}
