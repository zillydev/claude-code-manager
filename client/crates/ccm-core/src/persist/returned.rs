//! `returned.json`: texts of prompts Claude never read, kept per session when hosts are torn down with no window to
//! take them back (`{"<session>": ["text", …]}`), and handed to the session's composer when it is next shown.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ccm_domain::session::SessionId;

use super::file::{self, OnDisk};

type Kept = BTreeMap<String, Vec<String>>;

/// The returned-prompts file at one path. Every store on the path shares one lock, so two windows taking one
/// session's texts at once hand them to one of them.
#[derive(Clone, Debug)]
pub struct ReturnedStore {
    path: PathBuf,
    lock: Arc<Mutex<u64>>,
}

impl ReturnedStore {
    /// The file at `path`; nothing is read until the first call.
    pub fn new(path: impl Into<PathBuf>) -> ReturnedStore {
        let path = path.into();
        let lock = file::lock_for(&path);
        ReturnedStore { path, lock }
    }

    /// The file this store reads and writes.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends `texts` after any already kept for `session`; nothing to keep writes nothing.
    pub fn keep(&self, session: &SessionId, texts: Vec<String>) -> io::Result<()> {
        self.keep_all([(session.clone(), texts)])
    }

    /// `keep` for every torn-down host at once, in one write.
    pub fn keep_all(&self, unread: impl IntoIterator<Item = (SessionId, Vec<String>)>) -> io::Result<()> {
        let _held = file::hold(&self.lock);
        let (mut kept, malformed) = self.read()?;
        let mut changed = false;
        for (session, texts) in unread {
            if !texts.is_empty() {
                kept.entry(session.into()).or_default().extend(texts);
                changed = true;
            }
        }
        if !changed {
            return Ok(());
        }
        if malformed {
            file::set_aside(&self.path)?;
        }
        file::write_json(&self.path, &kept)
    }

    /// Removes and returns the texts kept for `session`, oldest first; the file goes once nothing is kept in it.
    pub fn take(&self, session: &SessionId) -> io::Result<Vec<String>> {
        let _held = file::hold(&self.lock);
        let (mut kept, _) = self.read()?;
        let Some(texts) = kept.remove(session.as_str()) else { return Ok(Vec::new()) };
        if kept.is_empty() {
            match std::fs::remove_file(&self.path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        } else {
            file::write_json(&self.path, &kept)?;
        }
        Ok(texts)
    }

    /// What the file keeps, and whether it did not parse (it keeps nothing then, and is set aside before a keep
    /// replaces it). An unreadable file is an error.
    fn read(&self) -> io::Result<(Kept, bool)> {
        Ok(match file::read_doc::<Kept>(&self.path)? {
            OnDisk::Doc(kept) => (kept, false),
            OnDisk::Missing => (Kept::new(), false),
            OnDisk::Malformed => (Kept::new(), true),
        })
    }
}
