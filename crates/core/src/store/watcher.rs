use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime};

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

/// How often [`watch_agy_session`] looks at the WAL: a step shows this soon after agy commits it. A look is a `stat`
/// and a 96-byte read; a change costs the tail a render of the session (about 12 ms for a 200-turn one in release).
pub const WAL_POLL: Duration = Duration::from_millis(250);

/// Watches an `agy` session's files through directories `agy` already made: ccm never creates one in its tree.
/// `agy` holds its WAL open, and macOS reports a file's writes only once it is closed, so the WAL and its WAL-index
/// header are polled while the watcher lives; the export in `logs/`, which [`AgyLogs::watch`] follows down to as `agy`
/// makes the way, is written with the step after, and wakes it too.
pub fn watch_agy_session(db_path: &Path, tx: Sender<()>) -> Result<(FileWatcher, AgyLogs)> {
    let files = SessionFiles::from_db(db_path).ok_or_else(|| anyhow!("not an agy session: {}", db_path.display()))?;
    let id = files.id.to_string();
    let logs = files.transcript().parent().map(Path::to_path_buf).unwrap_or_default();
    // root/brain, brain/<id>, .system_generated, logs: each one's arrival is a change on the way to the export.
    let way: Vec<PathBuf> = logs.ancestors().take_while(|d| d.starts_with(files.root.join("brain"))).map(Path::to_path_buf).collect();
    let tails: Vec<PathBuf> = way.iter().filter_map(|d| d.strip_prefix(&files.root).ok().map(Path::to_path_buf)).collect();
    let wal = files.db.with_extension("db-wal");
    let polled = tx.clone();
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
    poll_wal(wal, polled, Arc::downgrade(&watcher))?;
    // Deepest first, then the root, whose `brain/` is the first step down.
    let mut dirs = way;
    dirs.push(files.root.clone());
    let mut logs = AgyLogs { watcher: Arc::downgrade(&watcher), dirs, watched: None };
    logs.watch();
    Ok((FileWatcher { _watcher: watcher }, logs))
}

/// The bytes of a `-shm` file that hold SQLite's WAL-index header, both copies (`mxFrame`, the change counter, the
/// salts): a commit is readable once SQLite rewrites them (sqlite.org/walformat.html).
const WAL_INDEX_HEADER: usize = 96;

/// What [`poll_wal`] compares between looks: the WAL's size and mtime, and the WAL-index header in `-shm`, which SQLite
/// writes through its memory map after the commit's last WAL write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct WalStamp {
    wal: Option<(u64, SystemTime)>,
    index: Option<[u8; WAL_INDEX_HEADER]>,
}

impl WalStamp {
    fn of(wal: &Path, shm: &Path) -> WalStamp {
        let index = std::fs::File::open(shm).ok().and_then(|mut f| {
            let mut header = [0u8; WAL_INDEX_HEADER];
            std::io::Read::read_exact(&mut f, &mut header).ok().map(|()| header)
        });
        let wal = std::fs::metadata(wal).ok().map(|m| (m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
        WalStamp { wal, index }
    }
}

/// A look at one of `agy`'s databases: its own size and mtime (a checkpoint, or a database not in WAL mode) and its
/// [`WalStamp`]; a commit moves one or the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DbStamp {
    db: Option<(u64, SystemTime)>,
    wal: WalStamp,
}

impl DbStamp {
    pub fn of(db: &Path) -> DbStamp {
        let own = std::fs::metadata(db).ok().map(|m| (m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
        DbStamp { db: own, wal: WalStamp::of(&super::agy::sidecar(db, "-wal"), &super::agy::sidecar(db, "-shm")) }
    }

    /// When the database or its WAL was last written.
    pub fn mtime(&self) -> Option<SystemTime> {
        [self.db, self.wal.wal].into_iter().flatten().map(|(_, at)| at).max()
    }
}

/// Sends on `tx` each time the WAL's [`WalStamp`] moves (or a file comes or goes), until `alive`'s watcher is dropped:
/// once when a commit's frames land and again when SQLite publishes it, should a look fall between the two.
fn poll_wal(wal: PathBuf, tx: Sender<()>, alive: Weak<Mutex<RecommendedWatcher>>) -> Result<()> {
    let shm = wal.with_extension("db-shm");
    let stamp = move || WalStamp::of(&wal, &shm);
    let mut last = stamp();
    std::thread::Builder::new().name("ccm-agy-wal".into()).spawn(move || {
        while alive.strong_count() > 0 {
            std::thread::sleep(WAL_POLL);
            let now = stamp();
            if now != last {
                last = now;
                if tx.send(()).is_err() {
                    return;
                }
            }
        }
    })?;
    Ok(())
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

    /// A commit moves a database's stamp whether or not it runs in WAL mode, and a stamp holds still with no commit.
    #[test]
    fn a_commit_moves_a_databases_stamp_in_either_journal_mode() {
        let dir = std::env::temp_dir().join(format!("cm-db-stamp-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        for wal in [false, true] {
            let db = dir.join(format!("steps-{wal}.db"));
            let conn = rusqlite::Connection::open(&db).unwrap();
            if wal {
                conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            }
            conn.execute("CREATE TABLE steps (idx integer PRIMARY KEY, status integer)", []).unwrap();
            conn.execute("INSERT INTO steps VALUES (1, 2)", []).unwrap();
            let before = DbStamp::of(&db);
            assert_eq!(DbStamp::of(&db), before, "no commit, no move (wal: {wal})");
            std::thread::sleep(Duration::from_millis(5));
            conn.execute("UPDATE steps SET status = 3 WHERE idx = 1", []).unwrap();
            assert_ne!(DbStamp::of(&db), before, "a status flip moves it (wal: {wal})");
        }
        let _ = fs::remove_dir_all(&dir);
    }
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

    /// agy keeps its WAL open for the whole session, so FSEvents reports none of its writes until agy closes it; the
    /// tail wakes on them all the same, and once the watcher is dropped nothing is left holding its sender.
    #[test]
    fn writes_to_a_wal_agy_holds_open_wake_the_tail() {
        use std::io::Write;
        let root = std::env::temp_dir().join(format!("cm-agy-wal-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("conversations")).unwrap();
        let root = root.canonicalize().unwrap();
        let db = root.join("conversations").join(format!("{}.db", uuid::Uuid::new_v4()));
        fs::write(&db, b"").unwrap();
        let mut wal = fs::OpenOptions::new().create(true).append(true).open(db.with_extension("db-wal")).unwrap();
        wal.write_all(b"header").unwrap();
        let (tx, rx) = channel();
        let (watcher, logs) = watch_agy_session(&db, tx).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        while rx.try_recv().is_ok() {}
        for step in 0..3 {
            wal.write_all(b"a step's rows").unwrap();
            rx.recv_timeout(Duration::from_secs(3)).unwrap_or_else(|_| panic!("step {step}'s write woke nothing"));
            std::thread::sleep(Duration::from_millis(400));
            while rx.try_recv().is_ok() {}
        }
        drop((watcher, logs));
        let gone = loop {
            match rx.recv_timeout(Duration::from_secs(3)) {
                Ok(()) => continue,
                Err(e) => break e,
            }
        };
        assert_eq!(gone, std::sync::mpsc::RecvTimeoutError::Disconnected, "a sender outlived the watcher");
        drop(wal);
        fs::remove_dir_all(&root).unwrap();
    }

    /// An agy session's database, empty, under a fresh root; removed when dropped.
    struct AgyDb(PathBuf);

    impl AgyDb {
        fn new(tag: &str) -> AgyDb {
            let root = std::env::temp_dir().join(format!("cm-agy-{tag}-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(root.join("conversations")).unwrap();
            AgyDb(root.canonicalize().unwrap().join("conversations").join(format!("{}.db", uuid::Uuid::new_v4())))
        }
    }

    impl Drop for AgyDb {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.parent().and_then(Path::parent).unwrap());
        }
    }

    fn quiet(rx: &std::sync::mpsc::Receiver<()>) {
        std::thread::sleep(WAL_POLL * 3);
        while rx.try_recv().is_ok() {}
    }

    /// SQLite writes a commit's frames to the WAL, then publishes it in the `-shm` WAL-index header. A look between
    /// the two wakes the tail before the commit is readable; the header's change wakes it again once it is.
    #[test]
    fn a_commit_published_after_its_last_wal_write_wakes_the_tail() {
        use std::io::{Seek, SeekFrom, Write};
        let db = AgyDb::new("commit");
        fs::write(&db.0, b"").unwrap();
        let mut wal = fs::OpenOptions::new().create(true).append(true).open(db.0.with_extension("db-wal")).unwrap();
        let mut shm = fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(db.0.with_extension("db-shm")).unwrap();
        shm.write_all(&[0u8; 32 * 1024]).unwrap();
        let (tx, rx) = channel();
        let (_w, _logs) = watch_agy_session(&db.0, tx).unwrap();
        quiet(&rx);
        wal.write_all(b"the commit's frames").unwrap();
        rx.recv_timeout(Duration::from_secs(3)).expect("the frames' write wakes the tail");
        quiet(&rx);
        shm.seek(SeekFrom::Start(16)).unwrap();
        shm.write_all(&7u32.to_ne_bytes()).unwrap();
        rx.recv_timeout(Duration::from_secs(3)).expect("the commit published in the WAL-index header woke nothing");
    }

    /// Each transaction a connection agy keeps open commits wakes the tail, as SQLite itself writes the files.
    #[test]
    fn each_sqlite_commit_through_a_connection_held_open_wakes_the_tail() {
        let db = AgyDb::new("sqlite");
        let conn = rusqlite::Connection::open(&db.0).unwrap();
        conn.execute_batch("pragma journal_mode = wal; create table steps(n integer, body text);").unwrap();
        let (tx, rx) = channel();
        let (_w, _logs) = watch_agy_session(&db.0, tx).unwrap();
        for n in 0..4 {
            quiet(&rx);
            conn.execute("insert into steps values (?1, ?2)", rusqlite::params![n, "x".repeat(5000)]).unwrap();
            rx.recv_timeout(Duration::from_secs(3)).unwrap_or_else(|_| panic!("commit {n} woke nothing"));
        }
    }
}
