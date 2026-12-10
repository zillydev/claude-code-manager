//! `returned.json`: texts of prompts Claude never read, kept per session when hosts are torn down with no window to
//! take them back (`{"<session>": ["text", …]}`), and handed to the session's composer when it is next shown. The Tauri
//! app shares that file, so the ids of every prompt handed back to a box live beside it in `<stem>-prompts.rune.json`
//! (`{"<session>": ["<prompt id>", …]}`) until a host of the session has made sure its CLI never runs them on its own
//! (Codex, whose queue outlives its process); a host that ends before it could leaves them for the next.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ccm_domain::backend::chat::PromptId;
use ccm_domain::session::SessionId;

use super::file::{self, OnDisk};

type Kept = BTreeMap<String, Vec<String>>;
type Given = BTreeMap<String, Vec<PromptId>>;

/// How many handed-back ids a session keeps until its next host takes them, newest last.
const GIVEN_PER_SESSION: usize = 64;

/// The returned-prompts file at one path. Every store on the path shares one lock, so two windows taking one
/// session's texts at once hand them to one of them.
#[derive(Clone, Debug)]
pub struct ReturnedStore {
    path: PathBuf,
    given: PathBuf,
    lock: Arc<Mutex<u64>>,
}

impl ReturnedStore {
    /// The file at `path`; nothing is read until the first call.
    pub fn new(path: impl Into<PathBuf>) -> ReturnedStore {
        let path: PathBuf = path.into();
        let stem = path.file_stem().map_or_else(|| "returned".into(), |s| s.to_string_lossy().into_owned());
        let given = path.with_file_name(format!("{stem}-prompts.rune.json"));
        let lock = file::lock_for(&path);
        ReturnedStore { path, given, lock }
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

    /// Notes the ids of prompts handed back to a box, after any already noted for each session.
    pub fn give_back(&self, given: impl IntoIterator<Item = (SessionId, Vec<PromptId>)>) -> io::Result<()> {
        let _held = file::hold(&self.lock);
        let (mut noted, malformed) = read_or_empty::<Given>(&self.given)?;
        let mut changed = false;
        for (session, prompts) in given {
            let ids = noted.entry(session.into()).or_default();
            for prompt in prompts {
                if !ids.contains(&prompt) {
                    ids.push(prompt);
                    changed = true;
                }
            }
            let over = ids.len().saturating_sub(GIVEN_PER_SESSION);
            ids.drain(..over);
        }
        if !changed {
            return Ok(());
        }
        if malformed {
            file::set_aside(&self.given)?;
        }
        file::write_json(&self.given, &noted)
    }

    /// The ids noted for `session`, oldest first.
    pub fn given_back(&self, session: &SessionId) -> io::Result<Vec<PromptId>> {
        let _held = file::hold(&self.lock);
        let (mut noted, _) = read_or_empty::<Given>(&self.given)?;
        Ok(noted.remove(session.as_str()).unwrap_or_default())
    }

    /// Forgets `prompts` of those noted for `session`: a host made sure its CLI never runs them. The file goes once
    /// nothing is noted in it.
    pub fn forget_given_back(&self, session: &SessionId, prompts: &[PromptId]) -> io::Result<()> {
        let _held = file::hold(&self.lock);
        let (mut noted, _) = read_or_empty::<Given>(&self.given)?;
        let Some(ids) = noted.get_mut(session.as_str()) else { return Ok(()) };
        let before = ids.len();
        ids.retain(|p| !prompts.contains(p));
        if ids.len() == before {
            return Ok(());
        }
        if ids.is_empty() {
            noted.remove(session.as_str());
        }
        if noted.is_empty() {
            match std::fs::remove_file(&self.given) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        } else {
            file::write_json(&self.given, &noted)?;
        }
        Ok(())
    }

    /// What the file keeps, and whether it did not parse (it keeps nothing then, and is set aside before a keep
    /// replaces it). An unreadable file is an error.
    fn read(&self) -> io::Result<(Kept, bool)> {
        read_or_empty(&self.path)
    }
}

/// The document at `path` (empty when missing), and whether it did not parse.
fn read_or_empty<T: serde::de::DeserializeOwned + Default>(path: &Path) -> io::Result<(T, bool)> {
    Ok(match file::read_doc::<T>(path)? {
        OnDisk::Doc(doc) => (doc, false),
        OnDisk::Missing => (T::default(), false),
        OnDisk::Malformed => (T::default(), true),
    })
}
