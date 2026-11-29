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
/// `agy` holds its WAL open, and macOS reports a file's writes when it is closed, so the export in `logs/` is what
/// wakes the tail during a turn; [`AgyLogs::watch`] follows the way down to `logs/` as `agy` makes it.
pub fn watch_agy_session(db_path: &Path, tx: Sender<()>) -> Result<(FileWatcher, AgyLogs)> {
    let files = SessionFiles::from_db(db_path).ok_or_else(|| anyhow!("not an agy session: {}", db_path.display()))?;
    let id = files.id.to_string();
    let logs = files.transcript().parent().map(Path::to_path_buf).unwrap_or_default();
    // root/brain, brain/<id>, .system_generated, logs: each one's arrival is a change on the way to the export.
    let way: Vec<PathBuf> = logs.ancestors().take_while(|d| d.starts_with(files.root.join("brain"))).map(Path::to_path_buf).collect();
    let tails: Vec<PathBuf> = way.iter().filter_map(|d| d.strip_prefix(&files.root).ok().map(Path::to_path_buf)).collect();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<NotifyEvent>| {
        let wakes = |p: &PathBuf| is_session_file(p, &id) || tails.iter().any(|t| p.ends_with(t));
        if res.is_ok_and(|ev| is_change(&ev) && ev.paths.iter().any(wakes)) {
            let _ = tx.send(());
        }
    })?;
    let db_dir = files.db.parent().ok_or_else(|| anyhow!("no conversations dir"))?;
    watcher.watch(db_dir, RecursiveMode::NonRecursive)?;
    if let Some(annotations) = files.annotation().parent().filter(|d| d.is_dir()) {
        watcher.watch(annotations, RecursiveMode::NonRecursive)?;
    }
    let watcher = Arc::new(Mutex::new(watcher));
    // Deepest first, then the root, whose `brain/` is the first step down.
    let mut dirs = way;
    dirs.push(files.root.clone());
    let mut logs = AgyLogs { watcher: Arc::downgrade(&watcher), dirs, watched: None };
    logs.watch();
    Ok((FileWatcher { _watcher: watcher }, logs))
}

/// The way down to the session's `logs/`, deepest first, for the tail to follow as `agy` creates it.
pub struct AgyLogs {
    watcher: Weak<Mutex<RecommendedWatcher>>,
    dirs: Vec<PathBuf>,
    /// The index in `dirs` of the one watched.
    watched: Option<usize>,
}

impl AgyLogs {
    /// Watch the deepest directory on the way to `logs/` that exists now, in place of a shallower one; a no-op once
    /// `logs/` is watched or the watcher is gone.
    pub fn watch(&mut self) {
        let Some(deepest) = self.dirs.iter().position(|d| d.is_dir()) else { return };
        if self.watched.is_some_and(|w| w <= deepest) {
            return;
        }
        let Some(w) = self.watcher.upgrade() else { return };
        let Ok(mut w) = w.lock() else { return };
        if w.watch(&self.dirs[deepest], RecursiveMode::NonRecursive).is_ok() {
            if let Some(shallower) = self.watched.replace(deepest) {
                let _ = w.unwatch(&self.dirs[shallower]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    /// A first turn on a fresh agy home: `brain/`, the session's folder and `logs/` do not exist when the view opens,
    /// and the WAL's writes report nothing while agy holds it. Each step down must wake the tail, which follows it.
    #[test]
    fn the_tail_follows_agy_down_to_a_logs_dir_made_after_it_opened() {
        let root = std::env::temp_dir().join(format!("cm-agy-way-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let id = uuid::Uuid::new_v4();
        fs::create_dir_all(root.join("conversations")).unwrap();
        let db = root.join("conversations").join(format!("{id}.db"));
        fs::write(&db, b"").unwrap();
        let (tx, rx) = channel();
        let (_w, mut logs) = watch_agy_session(&db, tx).unwrap();
        assert_eq!(logs.watched, Some(4), "the root, with no brain/ yet");

        let files = SessionFiles::from_db(&db).unwrap();
        let logs_dir = files.transcript().parent().unwrap().to_path_buf();
        let generated = logs_dir.parent().unwrap().to_path_buf();
        for (dir, depth) in [(root.join("brain"), 3), (files.brain(), 2), (generated, 1), (logs_dir.clone(), 0)] {
            fs::create_dir(&dir).unwrap();
            rx.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| panic!("no wake for {}", dir.display()));
            while rx.try_recv().is_ok() {}
            logs.watch();
            assert_eq!(logs.watched, Some(depth), "{}", dir.display());
        }
        fs::write(logs_dir.join("transcript_full.jsonl"), b"{}\n").unwrap();
        rx.recv_timeout(Duration::from_secs(10)).expect("the export's write wakes the tail");
        fs::remove_dir_all(&root).unwrap();
    }
}
