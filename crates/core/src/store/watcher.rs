use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, Weak};

use anyhow::{anyhow, Result};
use notify::{Event as NotifyEvent, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use super::agy::SessionFiles;

/// A handle that keeps a notify watcher alive for the lifetime of the handle.
/// Drop to stop watching.
pub struct FileWatcher {
    _watcher: Arc<Mutex<RecommendedWatcher>>,
}

fn is_change(ev: &NotifyEvent) -> bool {
    matches!(ev.kind, EventKind::Modify(_) | EventKind::Create(_) | EventKind::Any)
}

/// Watch `path` for modify events. Each modify drops a `()` on `tx`. The
/// caller is responsible for debouncing + re-reading the file.
pub fn watch_file(path: &Path, tx: Sender<()>) -> Result<FileWatcher> {
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<NotifyEvent>| {
        if res.is_ok_and(|ev| is_change(&ev)) {
            let _ = tx.send(());
        }
    })?;
    watcher.watch(path, RecursiveMode::NonRecursive)?;
    Ok(FileWatcher { _watcher: Arc::new(Mutex::new(watcher)) })
}

/// Whether a changed file is one of the session's: its database and WAL, its rename, its export.
fn is_session_file(path: &Path, id: &str) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return false };
    name.starts_with(&format!("{id}.db")) || name == format!("{id}.pbtxt") || name == "transcript_full.jsonl"
}

/// Watches an `agy` session's files through directories `agy` already made: ccm never creates one in its tree.
/// The export's `logs/` is missing until the first step, so [`AgyLogs::watch`] adds it once it appears.
pub fn watch_agy_session(db_path: &Path, tx: Sender<()>) -> Result<(FileWatcher, AgyLogs)> {
    let files = SessionFiles::from_db(db_path).ok_or_else(|| anyhow!("not an agy session: {}", db_path.display()))?;
    let id = files.id.to_string();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<NotifyEvent>| {
        if res.is_ok_and(|ev| is_change(&ev) && ev.paths.iter().any(|p| is_session_file(p, &id))) {
            let _ = tx.send(());
        }
    })?;
    let db_dir = files.db.parent().ok_or_else(|| anyhow!("no conversations dir"))?;
    watcher.watch(db_dir, RecursiveMode::NonRecursive)?;
    if let Some(annotations) = files.annotation().parent().filter(|d| d.is_dir()) {
        watcher.watch(annotations, RecursiveMode::NonRecursive)?;
    }
    let watcher = Arc::new(Mutex::new(watcher));
    let mut logs = AgyLogs {
        watcher: Arc::downgrade(&watcher),
        dir: files.transcript().parent().map(Path::to_path_buf).unwrap_or_default(),
        watched: false,
    };
    logs.watch();
    Ok((FileWatcher { _watcher: watcher }, logs))
}

/// The session's `logs/` directory, for the tail to start watching once `agy` creates it.
pub struct AgyLogs {
    watcher: Weak<Mutex<RecommendedWatcher>>,
    dir: PathBuf,
    watched: bool,
}

impl AgyLogs {
    /// Watch `logs/` if it exists now; a no-op once it is watched or the watcher is gone.
    pub fn watch(&mut self) {
        if self.watched || !self.dir.is_dir() {
            return;
        }
        let Some(w) = self.watcher.upgrade() else { return };
        self.watched = w.lock().is_ok_and(|mut w| w.watch(&self.dir, RecursiveMode::NonRecursive).is_ok());
    }
}
