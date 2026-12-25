//! Prompt Stash attachment blobs in the catalog: what each machine's sidecar holds as this app last read or wrote it,
//! and stashes carried with their blobs to another machine once those are read.

use std::collections::BTreeSet;
use std::sync::Arc;

use ccm_core::Command;
use ccm_domain::MachineId;
use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::composer::ComposerCommand;

use super::{Data, Picture};

/// `StashBlobStore::read`'s answers for a blob file that will never read; any other failure may pass.
const GONE: [&str; 4] = ["not_found", "not_image", "too_large", "invalid_name"];

/// Whether a stash blob whose read failed with `why` is lost for good, so a stash may go on without it.
pub fn blob_gone(why: &str) -> bool {
    GONE.contains(&why)
}

/// A move of `from_key`'s stashes on `from` to `to_key` (on its own machine), waiting on blob reads from `from`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StashMove {
    from: MachineId,
    from_key: String,
    to_key: String,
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
        let waiting: Vec<StashMove> = self.stash_moves.iter().filter(|m| m.from == machine).cloned().collect();
        for m in waiting {
            self.move_stashes(&m.from_key, &m.to_key);
        }
    }

    /// Caches a stashed blob on `machine` (so pops and thumbnails need no read) and writes it there, held with the
    /// composer writes while `machine` is away so it lands ahead of the `PushStash` naming it.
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

    /// `from`'s stashes to `to` on another machine, oldest first so the newest stays on top: each one's read blobs are
    /// written there, then it is pushed there and only then removed here; a blob gone from disk is left behind and
    /// shows as missing there. At the first entry with a blob not yet read the move waits, asking for those reads, and
    /// goes on as they land (`stash_blob_read`). Going back from `to` to `from` calls a waiting move off, and nothing
    /// moves to a machine whose `ccm` cannot store stashes.
    pub(super) fn move_stashes(&mut self, from: &str, to: &str) {
        let (source, dest) = (self.composer_machine(from), self.composer_machine(to));
        self.stash_moves.retain(|m| ![(from, to), (to, from)].contains(&(m.from_key.as_str(), m.to_key.as_str())));
        if self.takes_stashes(&dest) != Some(true) {
            return;
        }
        let mut waiting = false;
        let mut unread = BTreeSet::new();
        for entry in self.composer.stashes(from).to_vec().into_iter().rev() {
            let mut blobs = Vec::new();
            for att in &entry.attachments {
                match self.stash_blobs.get(&source).and_then(|m| m.get(&att.blob)) {
                    Some(Picture::Read(image)) => blobs.push((att.blob.clone(), (**image).clone())),
                    Some(Picture::Missing(why)) if blob_gone(why) => {}
                    Some(Picture::Missing(_) | Picture::Asked) => waiting = true,
                    None => {
                        waiting = true;
                        unread.insert(att.blob.clone());
                    }
                }
            }
            if waiting {
                continue;
            }
            for (blob, image) in blobs {
                self.write_stash_blob(dest.clone(), blob, image);
            }
            let id = entry.id.clone();
            self.compose(ComposerCommand::PushStash { key: to.to_owned(), entry });
            self.compose(ComposerCommand::RemoveStash { key: from.to_owned(), id });
        }
        if waiting {
            let (from_key, to_key) = (from.to_owned(), to.to_owned());
            self.stash_moves.push(StashMove { from: source.clone(), from_key, to_key });
            // A read, not a document write: the supervisor replays it after a reconnect, so it never waits in the outbox.
            for blob in self.ask_stash_blobs(source.clone(), unread, false) {
                self.writes.push((source.clone(), Command::ReadStashBlob { blob }));
            }
        }
    }
}
