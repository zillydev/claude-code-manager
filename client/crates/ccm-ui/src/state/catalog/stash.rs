//! The image blobs of drafts and stashes in the catalog: what each machine's sidecar holds as this app last read or
//! wrote it, and drafts and stashes carried with their blobs to another machine once those are read.

use std::collections::BTreeSet;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ccm_core::Command;
use ccm_core::persist::stash_blob_name;
use ccm_domain::MachineId;
use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::composer::{ComposerCommand, ComposerDoc, Draft, StashAttachment};
use ccm_domain::machines::queue::return_to_box;

use super::chat::Handed;
use super::{Data, Picture};

/// `StashBlobStore::read`'s answers for a blob file that will never read; any other failure may pass.
const GONE: [&str; 4] = ["not_found", "not_image", "too_large", "invalid_name"];

/// Whether a blob whose read failed with `why` is lost for good, so its draft or stash may go on without it.
pub fn blob_gone(why: &str) -> bool {
    GONE.contains(&why)
}

/// What a `Move` carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moved {
    Stashes,
    /// `merges`: behind what `to_key` holds, rather than only into an empty box.
    Draft {
        merges: bool,
    },
}

/// A move from `from_key` on `from` to `to_key` (on its own machine), waiting on blob reads from `from`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Move {
    from: MachineId,
    from_key: String,
    to_key: String,
    what: Moved,
}

/// `image` as a draft or a stash names it.
pub(in crate::state) fn stored(name: Option<String>, image: &ImageAttachment) -> StashAttachment {
    let bytes = STANDARD.decode(&image.base64).unwrap_or_default();
    let blob = stash_blob_name(&bytes, &image.media_type);
    StashAttachment { blob, name, media_type: image.media_type.clone(), bytes: bytes.len() }
}

/// `doc`, from a daemon that stores a draft's text alone, with the images `held` has for its drafts.
fn with_images(held: &ComposerDoc, mut doc: ComposerDoc) -> ComposerDoc {
    for (key, draft) in held.drafts.iter().filter(|(_, d)| !d.attachments.is_empty()) {
        let kept = doc.drafts.entry(key.clone()).or_insert_with(|| Draft { text: String::new(), ..draft.clone() });
        kept.attachments.clone_from(&draft.attachments);
    }
    doc
}

impl Data {
    /// Records a stash attachment blob read (or error) from `machine`.
    pub(super) fn stash_blob_read(&mut self, machine: MachineId, blob: String, read: Result<ImageAttachment, String>) {
        let picture = read.map_or_else(Picture::Missing, |image| Picture::Read(Arc::new(image)));
        if self.stash_blobs.get(&machine).and_then(|m| m.get(&blob)) == Some(&picture) {
            return;
        }
        Arc::make_mut(&mut self.stash_blobs).entry(machine.clone()).or_default().insert(blob, picture);
        self.versions.pictures += 1;
        let waiting: Vec<Move> = self.moves.iter().filter(|m| m.from == machine).cloned().collect();
        for m in waiting {
            match m.what {
                Moved::Stashes => self.move_stashes(&m.from_key, &m.to_key, false),
                Moved::Draft { merges } => self.carry_draft(&m.from_key, &m.to_key, merges, false),
            }
        }
    }

    /// Caches a blob on `machine` (so pops and thumbnails need no read) and writes it there, held with the composer
    /// writes while `machine` is away so it lands ahead of the draft or stash naming it.
    pub(in crate::state) fn write_stash_blob(&mut self, machine: MachineId, blob: String, image: ImageAttachment) {
        let picture = Picture::Read(Arc::new(image.clone()));
        Arc::make_mut(&mut self.stash_blobs).entry(machine.clone()).or_default().insert(blob.clone(), picture);
        self.versions.pictures += 1;
        self.write(machine, Command::WriteStashBlob { blob, image });
    }

    /// Of `blobs`, returns those not yet cached or in-flight on `machine` and marks them asked; with `retry`, also those
    /// whose last read failed in a way that may pass.
    pub(in crate::state) fn ask_stash_blobs(&mut self, machine: MachineId, blobs: BTreeSet<String>, retry: bool) -> Vec<String> {
        let known = self.stash_blobs.get(&machine);
        let wanted = |b: &String| match known.and_then(|m| m.get(b)) {
            None => true,
            Some(Picture::Missing(why)) => retry && !blob_gone(why),
            Some(Picture::Asked | Picture::Read(_)) => false,
        };
        let asks: Vec<String> = blobs.into_iter().filter(wanted).collect();
        if !asks.is_empty() {
            let map = Arc::make_mut(&mut self.stash_blobs).entry(machine).or_default();
            for blob in &asks {
                map.insert(blob.clone(), Picture::Asked);
            }
            self.versions.pictures += 1;
        }
        asks
    }

    /// A box still shows `image`: at hand as `machine`'s `blob`, and written there again when no stored draft or stash
    /// names it, as its file went with the last that did.
    pub(in crate::state) fn keep_blob(&mut self, machine: &MachineId, blob: &str, image: &ImageAttachment) {
        if self.docs_of(machine).is_some_and(|d| d.composer.blobs().contains(blob)) {
            self.cache_blob(machine.clone(), blob, image);
        } else {
            self.write_draft_blob(machine, blob, image);
        }
    }

    /// Caches `image` as `machine`'s `blob`, whether or not the file is there.
    fn cache_blob(&mut self, machine: MachineId, blob: &str, image: &ImageAttachment) {
        let cached = Arc::make_mut(&mut self.stash_blobs).entry(machine).or_default();
        if !matches!(cached.get(blob), Some(Picture::Read(_))) {
            cached.insert(blob.to_owned(), Picture::Read(Arc::new(image.clone())));
            self.versions.pictures += 1;
        }
    }

    /// The blobs only `before` named are off `machine`'s disk, so their bytes leave the cache too.
    pub(super) fn drop_blobs(&mut self, machine: &MachineId, before: &ComposerDoc) {
        let Some(after) = self.docs_of(machine).map(|d| Arc::clone(&d.composer)) else { return };
        let (before, after) = (before.blobs(), after.blobs());
        let dropped: Vec<&str> = before.difference(&after).copied().collect();
        if !dropped.is_empty()
            && let Some(cached) = Arc::make_mut(&mut self.stash_blobs).get_mut(machine)
        {
            cached.retain(|blob, _| !dropped.contains(&blob.as_str()));
        }
    }

    /// Writes a draft's blob to `machine`; one that cannot store it leaves it cached here alone (`take_composer`).
    fn write_draft_blob(&mut self, machine: &MachineId, blob: &str, image: &ImageAttachment) {
        if self.keeps_draft_images(machine) == Some(false) {
            self.cache_blob(machine.clone(), blob, image);
        } else {
            self.write_stash_blob(machine.clone(), blob.to_owned(), image.clone());
        }
    }

    /// The draft under `key` is `text` with `attachments`, of which `images` are at hand: the files its machine lacks go
    /// ahead of it.
    pub(in crate::state) fn store_draft<'a>(
        &mut self,
        key: &str,
        text: String,
        attachments: Vec<StashAttachment>,
        images: impl IntoIterator<Item = (&'a str, &'a ImageAttachment)>,
    ) {
        let machine = self.composer_machine(key);
        let held = Arc::clone(&self.docs_mut(&machine).composer);
        let held = held.blobs();
        for (blob, image) in images {
            if !held.contains(blob) {
                self.write_draft_blob(&machine, blob, image);
            }
        }
        self.compose(ComposerCommand::SetDraft { key: key.to_owned(), text, attachments });
    }

    /// Prompts handed back with no box to go in join the draft under `key`: their texts ahead of its own, their images
    /// after its own.
    pub(in crate::state) fn hand_to_draft(&mut self, key: &str, handed: Vec<Handed>) {
        let (texts, images): (Vec<String>, Vec<Vec<ImageAttachment>>) = handed.into_iter().map(|h| (h.text, h.images)).unzip();
        let images: Vec<(StashAttachment, ImageAttachment)> = images.into_iter().flatten().map(|i| (stored(None, &i), i)).collect();
        let text = return_to_box(self.composer.draft(key), &texts);
        let mut attachments = self.composer.draft_attachments(key).to_vec();
        attachments.extend(images.iter().map(|(a, _)| a.clone()));
        self.store_draft(key, text, attachments, images.iter().map(|(a, image)| (a.blob.as_str(), image)));
    }

    /// `machine`'s stored document arrived as `doc`. Images an older daemon there cannot store stay in memory, and are
    /// stored once a newer one answers in its place.
    pub(super) fn take_composer(&mut self, machine: &MachineId, doc: ComposerDoc) -> Vec<String> {
        let keeps = self.keeps_draft_images(machine) == Some(true);
        let docs = self.docs_mut(machine);
        let unkept = std::mem::take(&mut docs.unkept_images);
        let full = if keeps && !unkept { doc.clone() } else { with_images(&docs.composer, doc.clone()) };
        let missing: Vec<String> =
            full.drafts.iter().filter(|(key, d)| doc.draft_attachments(key) != d.attachments).map(|(key, _)| key.clone()).collect();
        docs.composer = Arc::new(full);
        docs.unkept_images = !keeps && !missing.is_empty();
        if keeps { missing } else { Vec::new() }
    }

    /// Stores again, images and all, the drafts under `keys` on `machine`, which could not take their images before.
    pub(super) fn store_images(&mut self, machine: &MachineId, keys: Vec<String>) {
        for key in keys {
            let Some(draft) = self.docs_mut(machine).composer.drafts.get(&key).cloned() else { continue };
            for att in &draft.attachments {
                if let Some(Picture::Read(image)) = self.stash_blobs.get(machine).and_then(|m| m.get(&att.blob)).cloned() {
                    self.write_stash_blob(machine.clone(), att.blob.clone(), (*image).clone());
                }
            }
            self.compose(ComposerCommand::SetDraft { key, text: draft.text, attachments: draft.attachments });
        }
    }

    /// The bytes of `attachments` on `machine`, but for those gone from it; `None` while any is still to be read, those
    /// worth asking for added to `unread`.
    fn read_blobs(
        &self,
        machine: &MachineId,
        attachments: &[StashAttachment],
        unread: &mut BTreeSet<String>,
    ) -> Option<Vec<(String, ImageAttachment)>> {
        let (mut blobs, mut waiting) = (Vec::new(), false);
        for att in attachments {
            match self.stash_blobs.get(machine).and_then(|m| m.get(&att.blob)) {
                Some(Picture::Read(image)) => blobs.push((att.blob.clone(), (**image).clone())),
                Some(Picture::Missing(why)) if blob_gone(why) => {}
                Some(Picture::Asked) => waiting = true,
                Some(Picture::Missing(_)) | None => {
                    waiting = true;
                    unread.insert(att.blob.clone());
                }
            }
        }
        (!waiting).then_some(blobs)
    }

    /// `m` waits for `unread`, asked of its machine; with `retry`, also those whose last read failed in a way that may
    /// pass.
    fn wait_for(&mut self, m: Move, unread: BTreeSet<String>, retry: bool) {
        let source = m.from.clone();
        self.moves.push(m);
        // A read, not a document write: the supervisor replays it after a reconnect, so it never waits in the outbox.
        for blob in self.ask_stash_blobs(source.clone(), unread, retry) {
            self.writes.push((source.clone(), Command::ReadStashBlob { blob }));
        }
    }

    /// No move of `from` to `to` or back waits any more, of its stashes or (`draft`) its draft.
    fn call_off(&mut self, from: &str, to: &str, draft: bool) {
        let pair = |m: &Move| [(from, to), (to, from)].contains(&(m.from_key.as_str(), m.to_key.as_str()));
        self.moves.retain(|m| !(pair(m) && matches!(m.what, Moved::Draft { .. }) == draft));
    }

    /// The user is editing the box under `key`, which a draft still on its way there would overwrite.
    pub(in crate::state) fn keep_box(&mut self, key: &str) {
        self.moves.retain(|m| !(m.to_key == key && matches!(m.what, Moved::Draft { merges: false })));
    }

    /// The draft under `from` to `to`, its images copied first when that is another machine's; one whose images are not
    /// read yet stays whole where it is until they are. It goes behind what `to` holds if it `merges`, else only into an
    /// empty box.
    pub(in crate::state) fn move_draft(&mut self, from: &str, to: &str, merges: bool) {
        self.carry_draft(from, to, merges, true);
    }

    fn carry_draft(&mut self, from: &str, to: &str, merges: bool, retry: bool) {
        self.call_off(from, to, true);
        let Some(mut draft) = self.composer.drafts.get(from).filter(|d| !d.is_empty()).cloned() else { return };
        if from == to || (!merges && self.composer.has_draft(to)) {
            return;
        }
        let (source, dest) = (self.composer_machine(from), self.composer_machine(to));
        if source != dest {
            let mut unread = BTreeSet::new();
            let Some(blobs) = self.read_blobs(&source, &draft.attachments, &mut unread) else {
                let what = Moved::Draft { merges };
                return self.wait_for(Move { from: source, from_key: from.to_owned(), to_key: to.to_owned(), what }, unread, retry);
            };
            draft.attachments.retain(|a| blobs.iter().any(|(blob, _)| *blob == a.blob));
            for (blob, image) in blobs {
                self.write_draft_blob(&dest, &blob, &image);
            }
        }
        let held = self.composer.drafts.get(to).cloned().unwrap_or_default();
        let text = return_to_box(&draft.text, &[held.text]);
        let attachments = [held.attachments, draft.attachments].concat();
        self.compose(ComposerCommand::SetDraft { key: to.to_owned(), text, attachments });
        self.compose(ComposerCommand::SetDraft { key: from.to_owned(), text: String::new(), attachments: Vec::new() });
    }

    /// The draft and stashes under `from` go to its folder's key `to`, the draft behind what another parked there.
    pub(in crate::state) fn park_draft(&mut self, from: &str, to: &str) {
        self.compose(ComposerCommand::MoveDraft { from: from.to_owned(), to: to.to_owned() });
        self.move_draft(from, to, true);
    }

    /// `from`'s stashes to `to` on another machine, oldest first so the newest stays on top: each one's read blobs are
    /// written there, then it is pushed there and only then removed here; a blob gone from disk is left behind and
    /// shows as missing there. At the first entry with a blob not yet read the move waits, asking for those reads, and
    /// goes on as they land (`stash_blob_read`). Going back from `to` to `from` calls a waiting move off, and nothing
    /// moves to a machine whose `ccm` cannot store stashes.
    pub(super) fn move_stashes(&mut self, from: &str, to: &str, retry: bool) {
        let (source, dest) = (self.composer_machine(from), self.composer_machine(to));
        self.call_off(from, to, false);
        if self.takes_stashes(&dest) != Some(true) {
            return;
        }
        let mut waiting = false;
        let mut unread = BTreeSet::new();
        for entry in self.composer.stashes(from).to_vec().into_iter().rev() {
            let blobs = self.read_blobs(&source, &entry.attachments, &mut unread);
            waiting |= blobs.is_none();
            let Some(blobs) = blobs.filter(|_| !waiting) else { continue };
            for (blob, image) in blobs {
                self.write_stash_blob(dest.clone(), blob, image);
            }
            let id = entry.id.clone();
            self.compose(ComposerCommand::PushStash { key: to.to_owned(), entry });
            self.compose(ComposerCommand::RemoveStash { key: from.to_owned(), id });
        }
        if waiting {
            let (from_key, to_key) = (from.to_owned(), to.to_owned());
            self.wait_for(Move { from: source, from_key, to_key, what: Moved::Stashes }, unread, retry);
        }
    }
}
