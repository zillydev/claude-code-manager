//! Another program's SQLite database, read while that program writes it: opened read-only, and stamped to tell whether a
//! commit moved it.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::{Connection, OpenFlags};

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

/// Open a database read-only. `immutable` creates no file beside it and never looks at its WAL: safe only while that is
/// missing or empty.
pub(crate) fn open_ro(db: &Path, immutable: bool) -> rusqlite::Result<Connection> {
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
    let conn = Connection::open_with_flags(uri, flags)?;
    conn.busy_timeout(Duration::from_millis(2000))?;
    conn.pragma_update(None, "query_only", true)?;
    // A WAL that can't be read fails on the first read, not on open.
    conn.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))?;
    Ok(conn)
}

/// The bytes of a `-shm` file that hold SQLite's WAL-index header, both copies (`mxFrame`, the change counter, the
/// salts): a commit is readable once SQLite rewrites them (sqlite.org/walformat.html).
const WAL_INDEX_HEADER: usize = 96;

/// Whether a WAL moved between two looks: its size and mtime, and the WAL-index header in `-shm`, which SQLite
/// writes through its memory map after the commit's last WAL write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct WalStamp {
    wal: Option<(u64, SystemTime)>,
    index: Option<[u8; WAL_INDEX_HEADER]>,
}

impl WalStamp {
    pub(super) fn of(wal: &Path, shm: &Path) -> WalStamp {
        let index = std::fs::File::open(shm).ok().and_then(|mut f| {
            let mut header = [0u8; WAL_INDEX_HEADER];
            std::io::Read::read_exact(&mut f, &mut header).ok().map(|()| header)
        });
        let wal = std::fs::metadata(wal).ok().map(|m| (m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
        WalStamp { wal, index }
    }
}

/// A look at another program's database: its size and mtime and its [`WalStamp`], one of which a commit moves. Taking one
/// closes `-shm`, which drops the locks of this process's own SQLite readers of that database.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DbStamp {
    db: Option<(u64, SystemTime)>,
    wal: WalStamp,
}

impl DbStamp {
    pub fn of(db: &Path) -> DbStamp {
        let own = std::fs::metadata(db).ok().map(|m| (m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
        DbStamp { db: own, wal: WalStamp::of(&sidecar(db, "-wal"), &sidecar(db, "-shm")) }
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
}
