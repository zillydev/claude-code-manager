//! Discovery's parse cache: each Claude Code session file's summary, message uuids and tool counts, kept in memory
//! for the poller's re-discovers and in `<cache dir>/discover-cache.db` across restarts. An entry is valid while its
//! file keeps the length and nanosecond mtime it was parsed at. The file is only ever a speed-up: whatever state it
//! is in, discovery returns what a cold parse would, and problems show only in [`CacheStats`].

mod codec;
mod sql;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use super::lineage::SessionUuids;
use crate::session::summary::SessionSummary;
use sql::Failure;

/// The table layout, kept in `pragma user_version`. What the rows hold is covered by [`PARSER_FP`] instead.
pub const SCHEMA_VERSION: i32 = 2;
pub const FILE_NAME: &str = "discover-cache.db";
/// A hash of the sources that decide what a row holds (build.rs), part of every row's key: rows another build wrote
/// are never hits, and they stay for that build, since the installed app and a dev build share one cache dir.
const PARSER_FP: &str = include!(concat!(env!("OUT_DIR"), "/parser_fp.rs"));

/// The cache one process keeps for every discover it runs. Building a second one on the same directory reads the
/// file as a new process would.
pub struct DiscoverCache {
    inner: Mutex<Inner>,
}

/// What the cache did since the last [`DiscoverCache::take_stats`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CacheStats {
    /// Rows read from the cache file.
    pub loaded: usize,
    /// Session files served without parsing them.
    pub hits: usize,
    /// Session files parsed: new, changed, or never cached.
    pub parsed: usize,
    /// Rows written to the cache file.
    pub written: usize,
    /// Entries of session files that are gone, removed.
    pub pruned: usize,
    /// The file held another schema version and was emptied.
    pub rebuilt: bool,
    /// The file was not a readable database and was replaced.
    pub recreated: bool,
    /// Another process held the file, so its writes wait for the next discover.
    pub write_deferred: bool,
    /// The file can't be used: this process caches in memory only.
    pub disabled: bool,
}

/// A session file's length and modification time when it was parsed. The length catches a write within the mtime's
/// resolution; an append-only file always grows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub len: u64,
    pub mtime: SystemTime,
}

impl Stamp {
    pub fn of(meta: &std::fs::Metadata) -> Stamp {
        Stamp { len: meta.len(), mtime: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH) }
    }
}

/// One parsed session file. `summary` is before the copy-lineage stamp, which every discover makes afresh from the
/// directory's `uuids`.
#[derive(Debug, Clone)]
pub(crate) struct CachedFile {
    pub stamp: Stamp,
    pub summary: SessionSummary,
    pub uuids: SessionUuids,
    pub tools: HashMap<String, usize>,
}

enum Db {
    /// No cache dir: entries live as long as the process.
    Memory,
    /// Opened on the first discover, so building a cache costs nothing at startup.
    Pending,
    Open(rusqlite::Connection),
    /// Unusable for the rest of this process.
    Off,
}

pub(crate) struct Inner {
    db: Db,
    path: Option<PathBuf>,
    fp: String,
    /// Shared rather than copied on a hit: a poll would otherwise duplicate every session's uuids.
    files: HashMap<PathBuf, Arc<CachedFile>>,
    /// `projects` dirs whose rows this process has read.
    loaded: HashSet<PathBuf>,
    /// Entries to write, and paths whose rows to delete, at the next flush.
    dirty: HashSet<PathBuf>,
    gone: HashSet<PathBuf>,
    /// Whether this process has written to the file and collected the rows of old builds, which it does once.
    collected: bool,
    /// The file is replaced at most once a process: a second failure means the problem is not the file.
    replaced: bool,
    pub stats: CacheStats,
}

impl DiscoverCache {
    pub fn in_memory() -> DiscoverCache {
        DiscoverCache::with(Db::Memory, None, PARSER_FP)
    }

    /// Cached in `<dir>/discover-cache.db`; nothing touches the disk until the first discover.
    pub fn in_dir(dir: &Path) -> DiscoverCache {
        #[cfg(test)]
        tests::assert_not_the_real_cache(dir);
        DiscoverCache::with(Db::Pending, Some(dir.join(FILE_NAME)), PARSER_FP)
    }

    /// [`DiscoverCache::in_dir`], or [`DiscoverCache::in_memory`] without a dir.
    pub fn from_dir(dir: Option<PathBuf>) -> DiscoverCache {
        dir.map_or_else(DiscoverCache::in_memory, |d| DiscoverCache::in_dir(&d))
    }

    fn with(db: Db, path: Option<PathBuf>, fp: &str) -> DiscoverCache {
        let inner = Inner {
            db,
            path,
            fp: fp.to_string(),
            files: HashMap::new(),
            loaded: HashSet::new(),
            dirty: HashSet::new(),
            gone: HashSet::new(),
            collected: false,
            replaced: false,
            stats: CacheStats::default(),
        };
        DiscoverCache { inner: Mutex::new(inner) }
    }

    /// The cache file, whether or not it exists yet; `None` for a cache in memory.
    pub fn db_path(&self) -> Option<PathBuf> {
        self.lock().path.clone()
    }

    pub fn take_stats(&self) -> CacheStats {
        std::mem::take(&mut self.lock().stats)
    }

    /// A discover that panicked mid-way leaves only whole entries behind, so a poisoned lock is still usable.
    pub(crate) fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Inner {
    /// The open connection, opening it on first use.
    fn conn(&mut self) -> Option<&mut rusqlite::Connection> {
        if matches!(self.db, Db::Pending) {
            let path = self.path.clone()?;
            match sql::open(&path) {
                Ok((conn, rebuilt)) => {
                    self.stats.rebuilt |= rebuilt;
                    self.db = Db::Open(conn);
                }
                // Another process is creating or rebuilding it: try again next discover.
                Err(Failure::Busy) => self.stats.write_deferred = true,
                Err(Failure::Corrupt) => {
                    self.replace();
                    if matches!(self.db, Db::Pending) {
                        return self.conn();
                    }
                }
                Err(Failure::Other) => self.disable(),
            }
        }
        match &mut self.db {
            Db::Open(conn) => Some(conn),
            _ => None,
        }
    }

    fn disable(&mut self) {
        self.db = Db::Off;
        self.stats.disabled = true;
    }

    /// Deletes a file that is not a readable database and starts a new one, which gets everything in memory.
    fn replace(&mut self) {
        self.db = Db::Off;
        let Some(path) = self.path.clone() else { return };
        if self.replaced || sql::remove(&path).is_err() {
            self.stats.disabled = true;
            return;
        }
        self.replaced = true;
        self.stats.recreated = true;
        self.db = Db::Pending;
        self.dirty = self.files.keys().cloned().collect();
        self.collected = false;
    }

    /// Reads the rows of `projects` once a process, so only files changed since the last run are parsed. A row that
    /// does not decode is a miss and is deleted.
    pub(crate) fn load(&mut self, projects: &Path) {
        if self.loaded.contains(projects) {
            return;
        }
        let fp = self.fp.clone();
        let Some(conn) = self.conn() else {
            if !matches!(self.db, Db::Pending) {
                self.loaded.insert(projects.to_path_buf());
            }
            return;
        };
        match sql::load(conn, &fp, projects) {
            Ok(rows) => {
                for (path, file) in rows {
                    match file {
                        Some(file) => {
                            if !self.files.contains_key(&path) {
                                self.stats.loaded += 1;
                                self.files.insert(path, Arc::new(file));
                            }
                        }
                        None => {
                            self.gone.insert(path);
                        }
                    }
                }
                self.loaded.insert(projects.to_path_buf());
            }
            // A checkpoint in another process: parse this time, read next time.
            Err(Failure::Busy) => {}
            Err(Failure::Corrupt) => self.replace(),
            Err(Failure::Other) => self.disable(),
        }
    }

    pub(crate) fn hit(&mut self, path: &Path, stamp: Stamp) -> Option<Arc<CachedFile>> {
        let file = self.files.get(path).filter(|f| f.stamp == stamp)?.clone();
        self.stats.hits += 1;
        Some(file)
    }

    pub(crate) fn put(&mut self, path: PathBuf, file: Arc<CachedFile>) {
        self.gone.remove(&path);
        self.dirty.insert(path.clone());
        self.files.insert(path, file);
    }

    /// Drops the entries of files under `projects` this walk did not serve: deleted, or no longer parsing. A file in
    /// a directory that could not be read may still exist, so it keeps its entry.
    pub(crate) fn prune(&mut self, projects: &Path, served: &HashSet<PathBuf>, unread: &HashSet<PathBuf>) {
        let stale: Vec<PathBuf> = self
            .files
            .keys()
            .filter(|p| p.starts_with(projects) && !served.contains(*p))
            .filter(|p| !p.parent().is_some_and(|d| unread.contains(d)))
            .cloned()
            .collect();
        for path in stale {
            self.files.remove(&path);
            self.dirty.remove(&path);
            self.gone.insert(path);
            self.stats.pruned += 1;
        }
    }

    /// Writes what changed since the last flush in one transaction. Never fails: a busy file keeps the changes for
    /// the next discover, and any other failure leaves this process on its memory cache.
    pub(crate) fn flush(&mut self) {
        if matches!(self.db, Db::Memory | Db::Off) {
            self.dirty.clear();
            self.gone.clear();
            return;
        }
        if self.dirty.is_empty() && self.gone.is_empty() && self.collected {
            return;
        }
        if self.conn().is_none() {
            return;
        }
        let Db::Open(conn) = &mut self.db else { return };
        let rows: Vec<(&Path, &CachedFile)> =
            self.dirty.iter().filter_map(|p| Some((p.as_path(), &**self.files.get(p)?))).collect();
        match sql::write(conn, &self.fp, &rows, &self.gone, !self.collected) {
            Ok(written) => {
                self.stats.written += written;
                self.dirty.clear();
                self.gone.clear();
                self.collected = true;
            }
            Err(Failure::Busy) => self.stats.write_deferred = true,
            Err(Failure::Corrupt) => {
                self.replace();
                if matches!(self.db, Db::Pending) {
                    self.flush();
                }
            }
            Err(Failure::Other) => self.disable(),
        }
    }

    #[cfg(test)]
    pub(crate) fn file(&self, path: &Path) -> Option<&CachedFile> {
        self.files.get(path).map(|f| &**f)
    }
}

#[cfg(test)]
mod tests;
