//! Prompt Stash state for one window's chat pane: ⌘S stashing & instant pop, anchored popover navigation/drop/clear,
//! swap-on-restore when the composer already holds a draft, and two-phase pops that wait for uncached attachment blobs.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ccm_domain::MachineId;
use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::composer::{ComposerCommand, StashAttachment, StashEntry};
use rune::Key;

use super::{Attached, Line};
use crate::chat::keys::Press;
use crate::chat::stash::{StashPanel, attachment_label, kept_warning, missing_warning, unread_warning};
use crate::state::State;
use crate::state::catalog::{Picture, blob_gone};
use crate::state::moment::Moment;
use crate::state::transcript::Thumb;

static NEXT_STASH_ID: AtomicU64 = AtomicU64::new(1);

/// A pop waiting on its entry's attachment blobs: the box and the stack stay untouched until every blob is read or
/// missing, so a send, a session switch or a restart in between loses nothing.
#[derive(Clone, Debug)]
pub(super) struct PendingPop {
    key: String,
    machine: MachineId,
    id: String,
}

impl State {
    /// The active composer's stash key: its draft key, but one for every start screen on a target, so what one window
    /// stashed is there for the next.
    pub fn stash_key(&self) -> Option<String> {
        self.chat.lazy.as_ref().map(|l| l.target.key_at(0)).or_else(|| self.chat.key.clone())
    }

    /// The stashed prompts for the active session/folder, newest first.
    pub fn stashes(&self) -> Vec<StashEntry> {
        let Some(key) = self.stash_key() else { return Vec::new() };
        self.shared.composer_doc().stashes(&key).to_vec()
    }

    pub fn stash_count(&self) -> usize {
        self.stash_key().map_or(0, |key| self.shared.composer_doc().stashes(&key).len())
    }

    /// Cached attachment blob state on the active session's machine.
    pub fn stash_blob(&self, blob: &str) -> Option<Picture> {
        self.shared.stash_blob(&self.active_machine(), blob)
    }

    /// Decoded thumbnail for a stashed attachment blob, once loaded.
    pub fn stash_thumb(&self, blob: &str) -> Option<Thumb> {
        let id = *self.chat.stash_thumbs.get(blob)?;
        Some(self.transcript.images.thumb(id))
    }

    /// ⌘S in the chat pane: stashes a non-empty draft, pops a lone stash when empty, opens the popover for 2+, or
    /// pops the highlighted row if the popover is already open. Ignored while a secret card owns the box.
    pub fn on_stash_shortcut(&mut self) -> bool {
        if self.chat_provider().is_none() || self.chat.draft.is_secure() {
            return false;
        }
        if let Some(panel) = &self.chat.stash {
            let entries = self.stashes();
            if let Some(entry) = panel.active_entry(&entries).cloned() {
                self.pop_stash(&entry.id);
            } else {
                self.chat.stash = None;
            }
            return true;
        }
        if self.box_has_content() {
            return self.stash_current();
        }
        let entries = self.stashes();
        match entries.as_slice() {
            [] => true,
            [only] => {
                let id = only.id.clone();
                self.pop_stash(&id);
                true
            }
            _ => {
                self.open_stash();
                true
            }
        }
    }

    /// Stashes the current composer text and attachments, clears the box, and shows the brief inline confirmation hint.
    /// A machine whose `ccm` cannot store stashes refuses on the line and keeps the draft.
    pub fn stash_current(&mut self) -> bool {
        if self.chat_provider().is_none() || self.chat.draft.is_secure() || !self.box_has_content() {
            return false;
        }
        let Some(key) = self.stash_key() else { return false };
        if let Some(text) = self.stash_refusal() {
            self.chat.line = Some(Line { text, send_anyway: false });
            return true;
        }
        let (unread, attachments) = (std::mem::take(&mut self.chat.restoring), std::mem::take(&mut self.chat.attachments));
        let entry = self.stash_entry(self.chat.draft.text.clone(), unread, &attachments);
        // The stash is stored before the draft clears, so a crash between the two duplicates rather than loses it.
        self.shared.compose(ComposerCommand::PushStash { key, entry });
        self.chat.pending_stash = None;
        self.chat.slash = None;
        self.chat.model = None;
        self.chat.tasks = None;
        self.chat.stash = None;
        self.chat.recall = None;
        self.set_box(String::new());
        self.store_draft();
        self.chat.stash_hint = Some(Moment::new(()));
        self.chat.draft.focused = true;
        true
    }

    /// Why the active machine cannot take a stash, if it cannot.
    fn stash_refusal(&self) -> Option<String> {
        let machine = self.active_machine();
        let label = || self.data.label_of(&machine);
        match self.data.takes_stashes(&machine) {
            Some(true) => None,
            Some(false) => Some(format!("{} runs an older ccm without Prompt Stash. Update ccm there to stash prompts.", label())),
            None => Some(format!("Prompt Stash waits until {} connects.", label())),
        }
    }

    /// Toggles the anchored Stash Popover (from clicking the toolbar chip), keeping focus in the composer.
    pub fn toggle_stash(&mut self) {
        if self.close_stash() {
            return;
        }
        if self.chat_provider().is_none() || self.chat.draft.is_secure() || self.stash_count() == 0 {
            return;
        }
        self.open_stash();
    }

    /// Opens the Stash Popover over the composer, pre-requesting attachment blobs for thumbnails and missing checks.
    pub fn open_stash(&mut self) {
        let entries = self.stashes();
        if entries.is_empty() {
            return;
        }
        self.chat.slash = None;
        self.chat.model = None;
        self.chat.tasks = None;
        self.chat.stash_hint = None;
        self.chat.draft.focused = true;
        self.chat.stash = Some(StashPanel::open(&entries));
        self.request_stash_blobs(&entries, true);
        self.sync_stash_thumbs(&entries);
    }

    pub fn close_stash(&mut self) -> bool {
        self.chat.stash.take().is_some()
    }

    pub fn hover_stash(&mut self, id: &str) {
        if let Some(panel) = self.chat.stash.as_mut() {
            panel.hover(id);
        }
    }

    /// Keys in the box while the Stash Popover is open; true when the popover handled the key.
    pub(super) fn stash_press(&mut self, p: &Press) -> bool {
        let m = p.ev.mods;
        let bare = !(m.shift || m.cmd || m.alt || m.ctrl || m.logo);
        let entries = self.stashes();
        match &p.ev.key {
            Key::Up | Key::Down if bare => {
                if let Some(panel) = self.chat.stash.as_mut() {
                    panel.step(&entries, p.ev.key == Key::Down);
                }
                true
            }
            // A held key acts once: its repeats neither pop and send, nor drop row after row.
            Key::Enter if bare => {
                if p.repeat {
                    return true;
                }
                self.chat.held.hold(p);
                if let Some(entry) = self.chat.stash.as_ref().and_then(|panel| panel.active_entry(&entries)) {
                    let id = entry.id.clone();
                    self.pop_stash(&id);
                } else {
                    self.chat.stash = None;
                }
                true
            }
            Key::Backspace | Key::Delete if (m.cmd || m.logo) && !m.ctrl && !m.alt && !m.shift => {
                if !p.repeat
                    && let Some(entry) = self.chat.stash.as_ref().and_then(|panel| panel.active_entry(&entries))
                {
                    let id = entry.id.clone();
                    self.drop_stash(&id);
                }
                true
            }
            // Only a literally empty box: Backspace through whitespace still edits it.
            Key::Backspace | Key::Delete if bare && self.chat.draft.text.is_empty() && !self.box_has_images() => {
                if !p.repeat
                    && let Some(entry) = self.chat.stash.as_ref().and_then(|panel| panel.active_entry(&entries))
                {
                    let id = entry.id.clone();
                    self.drop_stash(&id);
                }
                true
            }
            _ => false,
        }
    }

    /// Restores entry `id` into the composer once its attachment blobs are in (`advance_pending_pop`): text and
    /// images land together, any active draft is swapped onto the stack, and only then does `id` leave it.
    pub fn pop_stash(&mut self, id: &str) {
        let Some(key) = self.stash_key() else { return };
        self.chat.stash = None;
        self.chat.stash_hint = None;
        let Some(entry) = self.stashes().into_iter().find(|e| e.id == id) else {
            self.chat.pending_stash = None;
            return;
        };
        let machine = self.active_machine();
        self.chat.line = None;
        self.shared.want_stash_blobs(&machine, entry.attachments.iter().map(|a| a.blob.clone()).collect(), true);
        self.chat.pending_stash = Some(PendingPop { key, machine, id: entry.id });
        self.advance_pending_pop();
    }

    /// Drops entry `id` from the active stash stack, keeping the popover open on its neighbor if any remain.
    pub fn drop_stash(&mut self, id: &str) {
        let Some(key) = self.stash_key() else { return };
        let before = self.stashes();
        let removed_idx = before.iter().position(|e| e.id == id);
        self.shared.compose(ComposerCommand::RemoveStash { key, id: id.to_owned() });
        let after = self.stashes();
        if after.is_empty() {
            self.chat.stash = None;
        } else if let Some(panel) = self.chat.stash.as_mut() {
            panel.clamp(&after, removed_idx);
        }
    }

    /// Drops every stashed prompt for the active session/folder and closes the popover.
    pub fn clear_stashes(&mut self) {
        let Some(key) = self.stash_key() else { return };
        self.shared.compose(ComposerCommand::ClearStashes { key });
        self.chat.stash = None;
        self.chat.stash_hint = None;
    }

    /// Syncs the open stash popover, thumbnails, and any in-flight attachment restore when composer/pictures change.
    pub(in crate::state) fn follow_stash(&mut self) {
        if self.chat.stash.is_some() {
            let entries = self.stashes();
            if entries.is_empty() {
                self.chat.stash = None;
            } else {
                if let Some(panel) = self.chat.stash.as_mut() {
                    panel.clamp(&entries, None);
                }
                self.request_stash_blobs(&entries, false);
                self.sync_stash_thumbs(&entries);
            }
        }
        self.advance_pending_pop();
    }

    /// `text`, the draft's images `unread` so far and `attachments` as a new `StashEntry`, each attachment's blob written
    /// to the active machine, which holds the unread ones.
    fn stash_entry(&mut self, text: String, unread: Vec<StashAttachment>, attachments: &[Attached]) -> StashEntry {
        let machine = self.active_machine();
        let now_ms = self.shared.now_ms();
        let seq = NEXT_STASH_ID.fetch_add(1, Ordering::Relaxed);
        let id = format!("stash-{now_ms}-{seq}");
        let mut stashed = unread;
        for att in attachments {
            self.shared.write_stash_blob(&machine, att.blob.clone(), att.image.clone());
            self.chat.stash_thumbs.insert(att.blob.clone(), att.thumb);
            stashed.push(att.stored());
        }
        StashEntry { id, text, attachments: stashed, at_ms: now_ms }
    }

    /// `retry` belongs to a press alone: every answer calls `follow_stash`, so asking again there would never end.
    fn request_stash_blobs(&self, entries: &[StashEntry], retry: bool) {
        let blobs: BTreeSet<String> = entries.iter().flat_map(|e| e.attachments.iter()).map(|a| a.blob.clone()).collect();
        self.shared.want_stash_blobs(&self.active_machine(), blobs, retry);
    }

    fn sync_stash_thumbs(&mut self, entries: &[StashEntry]) {
        let machine = self.active_machine();
        for att in entries.iter().flat_map(|e| e.attachments.iter()) {
            if self.chat.stash_thumbs.contains_key(&att.blob) {
                continue;
            }
            if let Some(Picture::Read(image)) = self.shared.stash_blob(&machine, &att.blob) {
                let id = self.transcript.images.request(&image);
                self.chat.stash_thumbs.insert(att.blob.clone(), id);
            }
        }
    }

    /// Completes the pending pop once every blob is read or gone; drops it when its entry, key or box went away. A blob
    /// whose read may yet pass calls it off, since removing the entry would delete that blob; asked for again, the rest
    /// is restored and the entry stays.
    fn advance_pending_pop(&mut self) {
        let Some(pending) = self.chat.pending_stash.clone() else { return };
        let here = self.stash_key().as_deref() == Some(pending.key.as_str()) && !self.chat.draft.is_secure();
        let Some(entry) = here.then(|| self.stashes().into_iter().find(|e| e.id == pending.id)).flatten() else {
            self.chat.pending_stash = None;
            return;
        };
        let mut reads = Vec::with_capacity(entry.attachments.len());
        let mut unread = None;
        for (idx, att) in entry.attachments.iter().enumerate() {
            match self.shared.stash_blob(&pending.machine, &att.blob) {
                Some(Picture::Read(image)) => reads.push(Some(image)),
                Some(Picture::Missing(why)) if blob_gone(&why) => reads.push(None),
                Some(Picture::Missing(why)) => {
                    reads.push(None);
                    unread = unread.or(Some((attachment_label(att, idx).0, why)));
                }
                Some(Picture::Asked) | None => return,
            }
        }
        self.chat.pending_stash = None;
        let refused = self.chat.refused_stash.take();
        if let Some((name, why)) = &unread
            && refused.as_ref() != Some(&entry.id)
        {
            self.chat.line = Some(Line { text: unread_warning(name, why), send_anyway: false });
            self.chat.refused_stash = Some(entry.id);
            return;
        }
        self.restore_stash(pending.key, entry, reads, unread.is_some());
    }

    /// Puts `entry` in the box with `reads` (by attachment index; `None` is missing) and removes it from the stack unless
    /// `keep`. A draft in the box takes its place there first: removed before the push so a full stack evicts none, and
    /// pushed before the draft changes so the images the draft alone names stay on disk.
    fn restore_stash(&mut self, key: String, entry: StashEntry, reads: Vec<Option<Arc<ImageAttachment>>>, keep: bool) {
        let remove = ComposerCommand::RemoveStash { key: key.clone(), id: entry.id.clone() };
        let (unread, attachments) = (std::mem::take(&mut self.chat.restoring), std::mem::take(&mut self.chat.attachments));
        let swaps = !(self.chat.draft.text.trim().is_empty() && unread.is_empty() && attachments.is_empty());
        if swaps {
            if !keep {
                self.shared.compose(remove.clone());
            }
            let swapped = self.stash_entry(self.chat.draft.text.clone(), unread, &attachments);
            self.shared.compose(ComposerCommand::PushStash { key, entry: swapped });
        }
        self.chat.recall = None;
        self.set_box(entry.text.clone());
        let mut missing = Vec::new();
        for (idx, (att, read)) in entry.attachments.iter().zip(reads).enumerate() {
            match read {
                Some(image) => {
                    let attached = self.attached(att.clone(), (*image).clone());
                    self.chat.attachments.push(attached);
                }
                None => missing.push(attachment_label(att, idx).0),
            }
        }
        self.store_draft();
        self.chat.draft.focused = true;
        if !keep && !swaps {
            self.shared.compose(remove);
        }
        self.chat.line = (!missing.is_empty()).then(|| {
            let restored = entry.attachments.len() - missing.len();
            let text = if keep { kept_warning(&missing) } else { missing_warning(!entry.text.trim().is_empty(), restored, &missing) };
            Line { text, send_anyway: false }
        });
    }
}
