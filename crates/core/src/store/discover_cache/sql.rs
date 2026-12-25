//! The cache file: opening or rebuilding it, reading a root's rows, and writing changes in one transaction.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::types::Value;
use rusqlite::{params, Connection, ErrorCode, TransactionBehavior};

use super::codec::{self, COLUMNS};
use super::{CachedFile, SCHEMA_VERSION};

/// Short: another process holding the file costs a cold parse or a deferred write, never a stalled startup.
const BUSY: Duration = Duration::from_millis(100);
/// Builds whose rows are kept besides the running one's.
const OTHER_BUILDS_KEPT: i64 = 2;

pub(super) const SCHEMA: &str = "
create table builds(fp text primary key, last_seen integer not null);
create table claude_files(
  id integer primary key, fp text not null, path text not null, projects text not null,
  size integer not null, mtime_ns integer not null,
  project_label text not null, cwd text, git_branch text, title text not null, generated_title integer not null, latest_prompt text,
  last_event_ns integer, awaiting_input integer not null, total_tokens integer not null, model text, effort text,
  forked_from text, forked_from_message text, fork_boundary text, fork_label text,
  head blob, uuids blob not null, tools blob not null, derived blob,
  unique(fp, path));
create index claude_files_projects on claude_files(fp, projects);
create index claude_files_path on claude_files(path);
";

/// Run once per gone path, with discovery locked and the file's write lock held, so it must be an index lookup.
pub(super) const DELETE_GONE: &str = "delete from claude_files where path = ?1";
/// Run once per missing projects dir. Every row left by then belongs to a recorded build, and naming the builds lets
/// `claude_files_projects` serve it.
pub(super) const DELETE_DIR: &str = "delete from claude_files where fp in (select fp from builds) and projects = ?1";

/// How a cache operation failed, which decides what the cache does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Failure {
    /// Another process holds the file.
    Busy,
    /// The file is not a readable database.
    Corrupt,
    Other,
}

impl From<rusqlite::Error> for Failure {
    fn from(e: rusqlite::Error) -> Failure {
        match e.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Failure::Busy,
            Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => Failure::Corrupt,
            _ => Failure::Other,
        }
    }
}

impl From<std::io::Error> for Failure {
    fn from(_: std::io::Error) -> Failure {
        Failure::Other
    }
}

/// Opens the file, creating it or emptying one of another schema version (then `true`). Tables are dropped in a
/// transaction rather than the file deleted, which is safe while another process has it open.
pub(super) fn open(path: &Path) -> Result<(Connection, bool), Failure> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Created before SQLite opens it, so the file and its WAL are the user's alone from the start.
        std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(path)?;
    }
    let empty = std::fs::metadata(path)?.len() == 0;
    let mut conn = Connection::open(path)?;
    conn.busy_timeout(BUSY)?;
    // Only a new file takes it, and only before the WAL pragma writes its first page; an existing one needs a lock.
    if empty {
        conn.execute_batch("pragma auto_vacuum = incremental")?;
    }
    match conn.query_row("pragma journal_mode = wal", [], |_| Ok(())).map_err(Failure::from) {
        Ok(()) | Err(Failure::Busy) => {}
        Err(e) => return Err(e),
    }
    conn.execute_batch("pragma synchronous = normal")?;
    if user_version(&conn)? == SCHEMA_VERSION {
        return Ok((conn, false));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let found = user_version(&tx)?;
    if found != SCHEMA_VERSION {
        let tables: Vec<String> = tx
            .prepare("select name from sqlite_master where type = 'table' and name not like 'sqlite_%'")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for table in tables {
            tx.execute_batch(&format!("drop table \"{}\"", table.replace('"', "\"\"")))?;
        }
        tx.execute_batch(&format!("{SCHEMA} pragma user_version = {SCHEMA_VERSION};"))?;
    }
    tx.commit()?;
    Ok((conn, found != 0 && found != SCHEMA_VERSION))
}

fn user_version(conn: &Connection) -> rusqlite::Result<i32> {
    conn.query_row("pragma user_version", [], |r| r.get(0))
}

/// Deletes the file and its WAL; one already gone counts as deleted.
pub(super) fn remove(path: &Path) -> std::io::Result<()> {
    for suffix in ["", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        match std::fs::remove_file(&name) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// The rows build `fp` wrote under `projects`, each with its entry, or `None` for one that does not decode.
pub(super) fn load(conn: &Connection, fp: &str, projects: &Path) -> Result<Vec<(PathBuf, Option<CachedFile>)>, Failure> {
    let Some(projects) = projects.to_str() else { return Ok(Vec::new()) };
    let mut stmt = conn.prepare_cached(&format!("select {COLUMNS} from claude_files where fp = ?1 and projects = ?2"))?;
    let rows = stmt.query_map(params![fp, projects], codec::decode)?.collect::<Result<_, _>>()?;
    Ok(rows)
}

/// Deletes `gone` under every build, upserts `rows` under `fp`, records `fp` as seen now and, with `collect`, drops the
/// rows of builds not seen lately and of `projects` dirs that no longer exist. Returns the rows written.
pub(super) fn write(
    conn: &mut Connection,
    fp: &str,
    rows: &[(&Path, &CachedFile)],
    gone: &HashSet<PathBuf>,
    collect: bool,
) -> Result<usize, Failure> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    {
        let mut delete = tx.prepare_cached(DELETE_GONE)?;
        for path in gone.iter().filter_map(|p| p.to_str()) {
            delete.execute([path])?;
        }
    }
    let mut written = 0;
    {
        let placeholders = (2..=codec::COLUMN_COUNT + 1).map(|i| format!("?{i}")).collect::<Vec<_>>().join(", ");
        let updates = COLUMNS.split(", ").skip(1).map(|c| format!("{c} = excluded.{c}")).collect::<Vec<_>>().join(", ");
        let mut upsert = tx.prepare_cached(&format!(
            "insert into claude_files(fp, {COLUMNS}) values(?1, {placeholders}) on conflict(fp, path) do update set {updates}"
        ))?;
        for (path, file) in rows {
            let Some(values) = codec::encode(path, file) else { continue };
            upsert.execute(rusqlite::params_from_iter(std::iter::once(Value::Text(fp.to_string())).chain(values)))?;
            written += 1;
        }
    }
    // Every write, not only the first: a long-running build must stay among the builds seen most recently.
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    tx.execute(
        "insert into builds(fp, last_seen) values(?1, ?2) on conflict(fp) do update set last_seen = excluded.last_seen",
        params![fp, now],
    )?;
    if collect {
        collect_garbage(&tx, fp)?;
    }
    tx.commit()?;
    // Checkpointing and vacuuming only tidy the file: another process holding it just means not this time.
    if written > 100 {
        let _ = conn.query_row("pragma wal_checkpoint(truncate)", [], |_| Ok(()));
    }
    if collect {
        let _ = conn.execute_batch("pragma incremental_vacuum");
    }
    Ok(written)
}

fn collect_garbage(tx: &rusqlite::Transaction<'_>, fp: &str) -> Result<(), Failure> {
    tx.execute(
        "delete from builds where fp != ?1 and fp not in
           (select fp from builds where fp != ?1 order by last_seen desc, fp limit ?2)",
        params![fp, OTHER_BUILDS_KEPT],
    )?;
    tx.execute_batch("delete from claude_files where fp not in (select fp from builds)")?;
    let dirs: Vec<String> =
        tx.prepare("select distinct projects from claude_files")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for dir in dirs.into_iter().filter(|d| !Path::new(d).exists()) {
        tx.execute(DELETE_DIR, [dir])?;
    }
    Ok(())
}
