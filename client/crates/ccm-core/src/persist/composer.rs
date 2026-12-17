//! `composer.json`: each session's unsent draft and model pick, the start screen's drafts and each provider's default
//! pick (`backend::composer`). Writes are per key, read-change-write under the file's process-wide lock, and raise the
//! rev only when the file changed, so windows hearing writes out of order keep the newest.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ccm_domain::backend::composer::{ComposerCommand, ComposerDoc};

use super::file::{self, OnDisk};
use super::stash::StashBlobStore;

/// The stored document with its revision, as `Event::Composer` carries it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredComposer {
    pub rev: u64,
    pub doc: ComposerDoc,
}

/// The composer file at one path. Clones and other stores on the same path share its lock and rev.
#[derive(Clone, Debug)]
pub struct ComposerStore {
    path: PathBuf,
    blobs: StashBlobStore,
    rev: Arc<Mutex<u64>>,
}

impl ComposerStore {
    /// The file at `path`; nothing is read until the first call.
    pub fn new(path: impl Into<PathBuf>) -> ComposerStore {
        let path = path.into();
        let blobs = StashBlobStore::new(path.parent().unwrap_or_else(|| Path::new(".")).join("stash-attachments"));
        let rev = file::lock_for(&path);
        ComposerStore { path, blobs, rev }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn blobs(&self) -> &StashBlobStore {
        &self.blobs
    }

    /// The stored document at `now_ms`: what is older than 30 days is swept (and the file rewritten without it), orphan
    /// stash attachment blobs are garbage-collected, and a file that does not parse is set aside and replaced by an
    /// empty document. An unreadable file is an error.
    pub fn load(&self, now_ms: i64) -> io::Result<StoredComposer> {
        let stored = self.update(|doc| doc.swept(now_ms))?;
        let _ = self.blobs.gc(&stored.doc.stash_blobs());
        Ok(stored)
    }

    /// Answers a `Command::Composer` at `now_ms`; `Load` sweeps as `load` does.
    pub fn apply(&self, command: ComposerCommand, now_ms: i64) -> io::Result<StoredComposer> {
        match command {
            ComposerCommand::Load => self.load(now_ms),
            edit => self.update(|doc| doc.edited(edit, now_ms)),
        }
    }

    pub(crate) fn rekey(&self, from: &ccm_domain::SessionId, to: &ccm_domain::SessionId, now_ms: i64) -> io::Result<StoredComposer> {
        self.update(|doc| doc.rekeyed(from, to, now_ms))
    }

    /// Reads, changes and writes under the lock, so no other change lands between the read and the write.
    fn update(&self, change: impl FnOnce(&ComposerDoc) -> ComposerDoc) -> io::Result<StoredComposer> {
        let mut rev = file::hold(&self.rev);
        let _across = file::hold_across(&self.path);
        let (current, healing) = match file::read_doc::<ComposerDoc>(&self.path)? {
            OnDisk::Doc(doc) => (doc, false),
            OnDisk::Missing => (ComposerDoc::default(), false),
            OnDisk::Malformed => {
                file::set_aside(&self.path)?;
                (ComposerDoc::default(), true)
            }
        };
        let doc = change(&current);
        if doc != current || healing {
            file::write_json(&self.path, &doc)?;
            *rev += 1;
            let after = doc.stash_blobs();
            let dropped: Vec<&str> = current.stash_blobs().into_iter().filter(|b| !after.contains(b)).collect();
            self.blobs.remove_many(dropped);
        }
        Ok(StoredComposer { rev: *rev, doc })
    }
}
