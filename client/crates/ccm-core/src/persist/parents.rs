//! Durable spawn edges. The journal can expire while a worker's transcript is still listed.

use std::collections::BTreeMap;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use ccm_domain::SessionId;
use serde::{Deserialize, Serialize};

use super::file::{self, OnDisk};

type Parents = BTreeMap<String, String>;

#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    parents: Parents,
}

#[derive(Clone)]
pub struct ParentsStore {
    path: PathBuf,
    lock: Arc<Mutex<u64>>,
}

impl ParentsStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        Self { lock: file::lock_for(&path), path }
    }

    /// The inode distinguishes same-size atomic replacements even on coarse clocks.
    pub fn stamp(&self) -> io::Result<Option<(SystemTime, u64, u64)>> {
        match std::fs::metadata(&self.path) {
            Ok(m) => Ok(Some((m.modified()?, m.len(), m.ino()))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn read(&self) -> io::Result<OnDisk<Document>> {
        let doc = file::read_doc::<Document>(&self.path)?;
        if let OnDisk::Doc(d) = &doc
            && d.version != 1
        {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("unsupported spawn parents version {}", d.version)));
        }
        Ok(doc)
    }

    pub fn load(&self) -> io::Result<Parents> {
        let _guard = file::hold(&self.lock);
        match self.read()? {
            OnDisk::Doc(doc) => Ok(doc.parents),
            OnDisk::Missing | OnDisk::Malformed => Ok(Parents::new()),
        }
    }

    fn update(&self, edit: impl FnOnce(&mut Parents) -> bool) -> io::Result<()> {
        let _guard = file::hold(&self.lock);
        let _across = file::hold_across(&self.path);
        let mut doc = match self.read()? {
            OnDisk::Doc(doc) => doc,
            OnDisk::Missing => Document { version: 1, parents: Parents::new() },
            OnDisk::Malformed => {
                file::set_aside(&self.path)?;
                Document { version: 1, parents: Parents::new() }
            }
        };
        if edit(&mut doc.parents) {
            file::write_json(&self.path, &doc)?;
        }
        Ok(())
    }

    pub fn record(&self, child: &str, parent: &str) -> io::Result<()> {
        self.record_many([(child, parent)])
    }

    pub fn record_many(&self, pairs: impl IntoIterator<Item = (impl AsRef<str>, impl AsRef<str>)>) -> io::Result<()> {
        let mut pairs = pairs.into_iter().filter(|(child, parent)| child.as_ref() != parent.as_ref()).peekable();
        if pairs.peek().is_none() {
            return Ok(());
        }
        self.update(|parents| {
            let mut changed = false;
            for (child, parent) in pairs {
                let (child, parent) = (child.as_ref(), parent.as_ref());
                if parents.get(child).map(String::as_str) != Some(parent) {
                    parents.insert(child.to_owned(), parent.to_owned());
                    changed = true;
                }
            }
            changed
        })
    }

    pub fn rekey(&self, from: &str, to: &str) -> io::Result<()> {
        if from == to {
            return Ok(());
        }
        self.update(|parents| {
            let mut changed = false;
            if let Some(parent) = parents.remove(from) {
                parents.insert(to.to_owned(), parent);
                changed = true;
            }
            for parent in parents.values_mut() {
                if parent == from {
                    to.clone_into(parent);
                    changed = true;
                }
            }
            if parents.get(to).is_some_and(|p| p == to) {
                parents.remove(to);
                changed = true;
            }
            changed
        })
    }

    /// Surviving children still name a deleted parent so they share one stub.
    pub fn forget(&self, ids: &[SessionId]) -> io::Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        self.update(|parents| {
            let before = parents.len();
            for id in ids {
                parents.remove(id.as_str());
            }
            parents.len() != before
        })
    }
}
