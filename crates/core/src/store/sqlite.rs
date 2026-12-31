//! Another program's SQLite database, read while that program writes it: opened read-only, and stamped to tell whether a
//! commit moved it.

use std::ffi::{c_int, c_void};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::{ffi, Connection, OpenFlags};

/// `<path><suffix>`. SQLite names a database's WAL by appending to the whole file name.
pub fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Open another program's database read-only: immutable where it has no `-wal`, which SQLite would create, and where its
/// WAL can't be read, so a row may then be missing or stale. [`open_ro`] fails there instead.
pub fn open_db_ro(db: &Path) -> rusqlite::Result<Connection> {
    if !sidecar(db, "-wal").exists() {
        return open_ro(db, true);
    }
    open_ro(db, false).or_else(|wal_error| open_ro(db, true).map_err(|_| wal_error))
}

/// Create ccm's own database file for the user alone, so its WAL is too. One that exists is not opened: closing it would
/// drop the locks this process's SQLite holds on it.
pub fn create_private(path: &Path) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    match options.open(path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    }
}

/// Open a database read-only. `immutable` creates no file beside it and never looks at its WAL: safe only while that is
/// missing or empty.
pub(crate) fn open_ro(db: &Path, immutable: bool) -> rusqlite::Result<Connection> {
    let conn = connect_ro(db, immutable)?;
    conn.busy_timeout(Duration::from_millis(2000))?;
    conn.pragma_update(None, "query_only", true)?;
    // A WAL that can't be read fails on the first read, not on open.
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))?;
    Ok(conn)
}

/// A read-only connection that has read nothing yet.
fn connect_ro(db: &Path, immutable: bool) -> rusqlite::Result<Connection> {
    let mut uri = String::from("file:");
    for b in db.to_string_lossy().bytes() {
        // The characters SQLite's URI parser treats as syntax.
        if matches!(b, b'%' | b'?' | b'#') || !b.is_ascii() {
            uri.push_str(&format!("%{b:02X}"));
        } else {
            uri.push(b as char);
        }
    }
    uri.push_str(if immutable { "?immutable=1" } else { "?mode=ro" });
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI;
    Connection::open_with_flags(uri, flags)
}

/// The first `u32`s of a `-shm` file: SQLite's WAL-index header, both copies (`mxFrame`, the change counter, the salts).
/// A commit is readable once SQLite rewrites them (sqlite.org/walformat.html).
type WalIndexHeader = [u32; 24];

/// The size SQLite maps a WAL-index in, which every user of one shared mapping must ask for.
const WAL_INDEX_REGION: c_int = 32 * 1024;

/// A database's `-shm` as SQLite maps it: closing one opened here would drop this process's locks on it, and a writer then
/// truncates it under a reader (sqlite.org/howtocorrupt.html, 2.2).
struct WalIndex {
    file: *mut ffi::sqlite3_file,
    methods: *const ffi::sqlite3_io_methods,
    /// Owns `file` and `methods`, and closes after `drop` let go of both.
    _conn: Connection,
}

impl WalIndex {
    /// Holds the shared lock of `db`, without which its last writer deletes `-shm` and `-wal` as it closes; `None` where one
    /// is closing now or there is no `-shm`.
    fn hold(db: &Path) -> Option<WalIndex> {
        let conn = connect_ro(db, false).ok()?;
        let mut file: *mut ffi::sqlite3_file = std::ptr::null_mut();
        // SAFETY: SQLite gives out the open main database file, which lives as long as `conn`.
        let index = unsafe {
            let out = std::ptr::from_mut(&mut file).cast::<c_void>();
            if ffi::sqlite3_file_control(conn.handle(), c"main".as_ptr(), ffi::SQLITE_FCNTL_FILE_POINTER, out) != ffi::SQLITE_OK {
                return None;
            }
            let methods = file.as_ref()?.pMethods;
            let io = methods.as_ref()?;
            if io.xLock?(file, ffi::SQLITE_LOCK_SHARED) != ffi::SQLITE_OK {
                return None;
            }
            WalIndex { file, methods, _conn: conn }
        };
        // SQLite would create a missing one. Under the lock none goes missing any more.
        sidecar(db, "-shm").exists().then_some(index)
    }

    /// `None` while no other connection has the database open.
    fn header(&self) -> Option<WalIndexHeader> {
        let mut region: *mut c_void = std::ptr::null_mut();
        // SAFETY: `file` is open and a mapped region stays so until `drop`. Other processes write it meanwhile, hence
        // volatile; a torn copy is only a stamp that differs from the next.
        unsafe {
            (*self.methods).xShmMap?(self.file, 0, WAL_INDEX_REGION, 0, &mut region);
            (!region.is_null()).then(|| std::ptr::read_volatile(region.cast::<WalIndexHeader>()))
        }
    }
}

impl Drop for WalIndex {
    fn drop(&mut self) {
        // SAFETY: `_conn` still holds `file` open, and unmapping what was never mapped does nothing.
        unsafe {
            if let Some(unmap) = (*self.methods).xShmUnmap {
                unmap(self.file, 0);
            }
            if let Some(unlock) = (*self.methods).xUnlock {
                unlock(self.file, ffi::SQLITE_LOCK_NONE);
            }
        }
    }
}

/// Whether a WAL moved between two looks: its size and mtime, and the WAL-index header, which SQLite writes through its
/// memory map after the commit's last WAL write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct WalStamp {
    wal: Option<(u64, SystemTime)>,
    index: Option<WalIndexHeader>,
}

impl WalStamp {
    pub(super) fn of(db: &Path) -> WalStamp {
        let wal = std::fs::metadata(sidecar(db, "-wal")).ok().map(|m| (m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
        // An empty WAL holds no commit to publish, and most idle sessions keep one: they cost no connection.
        let index = wal.filter(|(len, _)| *len > 0).and_then(|_| WalIndex::hold(db)?.header());
        WalStamp { wal, index }
    }
}

/// A look at another program's database: its size and mtime and its [`WalStamp`], one of which a commit moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DbStamp {
    db: Option<(u64, SystemTime)>,
    wal: WalStamp,
}

impl DbStamp {
    pub fn of(db: &Path) -> DbStamp {
        let own = std::fs::metadata(db).ok().map(|m| (m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
        DbStamp { db: own, wal: WalStamp::of(db) }
    }

    /// When the database or its WAL was last written.
    pub fn mtime(&self) -> Option<SystemTime> {
        [self.db, self.wal.wal].into_iter().flatten().map(|(_, at)| at).max()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// A WAL that can't be read leaves the caller the choice: the rows of the last checkpoint, or the error.
    #[test]
    #[cfg(unix)]
    fn an_unreadable_wal_reads_as_the_last_checkpoint_or_fails() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("cm-db-wal-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("steps.db");
        let writer = rusqlite::Connection::open(&db).unwrap();
        writer.execute_batch("pragma journal_mode = wal; create table steps (idx integer); insert into steps values (1); pragma wal_checkpoint(truncate); insert into steps values (2)").unwrap();
        let count = |conn: rusqlite::Result<Connection>| conn?.query_row("select count(*) from steps", [], |r| r.get::<_, i64>(0));
        assert_eq!((count(open_db_ro(&db)), count(open_ro(&db, false))), (Ok(2), Ok(2)));
        fs::set_permissions(sidecar(&db, "-wal"), fs::Permissions::from_mode(0o000)).unwrap();
        assert_eq!(count(open_db_ro(&db)), Ok(1));
        assert!(count(open_ro(&db, false)).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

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

    /// Whether this process holds a POSIX lock on `path`. Asked from a forked child: a process never sees its own.
    #[cfg(unix)]
    fn locked(path: &Path) -> bool {
        let path = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: the child makes only async-signal-safe calls before `_exit`.
        unsafe {
            let child = libc::fork();
            if child == 0 {
                let fd = libc::open(path.as_ptr(), libc::O_RDWR);
                let mut lock: libc::flock = std::mem::zeroed();
                lock.l_type = libc::F_WRLCK as libc::c_short;
                let asked = libc::fcntl(fd, libc::F_GETLK, &mut lock);
                libc::_exit(if fd < 0 || asked != 0 { 2 } else { i32::from(lock.l_type != libc::F_UNLCK as libc::c_short) });
            }
            let mut status = 0;
            assert_eq!(libc::waitpid(child, &mut status, 0), child);
            assert!(libc::WIFEXITED(status) && libc::WEXITSTATUS(status) < 2, "could not ask for {path:?}'s locks");
            libc::WEXITSTATUS(status) == 1
        }
    }

    /// A writer that finds `-shm` unlocked truncates it, and a reader still mapping it dies of SIGBUS.
    #[test]
    #[cfg(unix)]
    fn a_stamp_keeps_the_locks_of_this_processs_readers() {
        let dir = std::env::temp_dir().join(format!("cm-db-locks-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("steps.db");
        let writer = rusqlite::Connection::open(&db).unwrap();
        writer.execute_batch("pragma journal_mode = wal; create table steps (idx integer); insert into steps values (1)").unwrap();
        let reader = open_db_ro(&db).unwrap();
        reader.execute_batch("begin; select * from steps").unwrap();
        drop(writer);
        let locks = || (locked(&db), locked(&sidecar(&db, "-shm")));
        assert_eq!(locks(), (true, true), "a reader holds both");
        assert!(DbStamp::of(&db).wal.index.is_some(), "the stamp reads the WAL index");
        assert_eq!(locks(), (true, true), "a stamp dropped a reader's lock");
        create_private(&db).unwrap();
        assert_eq!(locks(), (true, true), "creating a file that exists dropped a reader's lock");
        drop(reader);
        assert_eq!(locks(), (false, false));
        let _ = fs::remove_dir_all(&dir);
    }

    /// The last writer to close deletes both files, and a reader that joined the old mapping would then miss every commit.
    #[test]
    fn a_stamp_under_way_keeps_the_last_writer_from_deleting_the_wal() {
        let dir = std::env::temp_dir().join(format!("cm-db-hold-{}-{}", std::process::id(), uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let db = dir.join("steps.db");
        let open = || {
            let writer = rusqlite::Connection::open(&db).unwrap();
            writer.execute_batch("pragma journal_mode = wal; create table if not exists steps (idx integer); insert into steps values (1)").unwrap();
            writer
        };
        let left = || ["-wal", "-shm"].map(|suffix| sidecar(&db, suffix).exists());
        let writer = open();
        let index = WalIndex::hold(&db).unwrap();
        assert!(index.header().is_some());
        drop(writer);
        assert_eq!(left(), [true, true], "the writer deleted what the stamp has mapped");
        drop(index);
        drop(open());
        assert_eq!(left(), [false, false], "a stamp that is over holds nothing");
        let _ = fs::remove_dir_all(&dir);
    }
}
