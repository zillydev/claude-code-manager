//! `conversation_summaries.db`: one row per conversation agy knows, read for discovery's titles and workspaces, the
//! running state, and which subagents of a session still work.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use uuid::Uuid;

use super::{proto, truthy};
use crate::store::sqlite::{open_db_ro, DbStamp};

/// A conversation's row in `conversation_summaries.db`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SummaryRow {
    pub title: String,
    /// The first workspace it was opened in.
    pub workspace: Option<String>,
    /// `agy` recorded it as mid-run. A process that died leaves this set.
    pub running: bool,
    /// The parent trajectory is idle but still holds work that delays turn release.
    pub waiting: bool,
}

/// A subagent's row: its parent, and whether it still works.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChildRow {
    pub parent: Uuid,
    /// Its status is `RUNNING`.
    pub running: bool,
    /// It finished its turn but holds work of its own (a background command, a subagent).
    pub not_fully_idle: bool,
    pub killed: bool,
}

impl ChildRow {
    /// Whether it still works: running or not fully idle, and not killed. Its manifest says `ALIVE` long after it ends.
    pub fn live(&self) -> bool {
        (self.running || self.not_fully_idle) && !self.killed
    }
}

/// `conversation_summaries.db`, as far as discovery, status and the background tasks read it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summaries {
    /// The conversations `agy` itself started in a terminal.
    pub rows: HashMap<Uuid, SummaryRow>,
    /// Conversations that are not sessions to list: the desktop app's, and subagents'.
    pub excluded: HashSet<Uuid>,
    /// Subagents' rows, by their own conversation id.
    pub children: HashMap<Uuid, ChildRow>,
}

fn read_summaries(db: &Path) -> rusqlite::Result<Summaries> {
    let conn = open_db_ro(db)?;
    let mut stmt = conn.prepare(
        "SELECT conversation_id, title, workspace_uris, status, app_data_dir, parent_conversation_id, nesting_depth, killed, \
         not_fully_idle FROM conversation_summaries",
    )?;
    let mut out = Summaries::default();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let Some(id) = row.get::<_, Option<String>>(0)?.and_then(|s| Uuid::parse_str(&s).ok()) else { continue };
        let text = |i: usize| row.get::<_, Option<String>>(i).map(Option::unwrap_or_default);
        let (app, parent) = (text(4)?, text(5)?);
        let nested = row.get::<_, Option<i64>>(6)?.unwrap_or(0) > 0;
        let (status, killed, not_fully_idle) = (text(3)?, truthy(row.get(7)?), truthy(row.get(8)?));
        let running = status.ends_with("RUNNING");
        if let Ok(parent) = Uuid::parse_str(&parent) {
            out.children.insert(id, ChildRow { parent, running, not_fully_idle, killed });
        }
        if (!app.is_empty() && app != "antigravity-cli") || !parent.is_empty() || nested {
            out.excluded.insert(id);
            continue;
        }
        let workspace = serde_json::from_str::<Vec<String>>(&text(2)?)
            .ok()
            .and_then(|uris| uris.first().and_then(|u| proto::uri_to_path(u)));
        let waiting = status == "CASCADE_RUN_STATUS_IDLE" && not_fully_idle && !killed;
        out.rows.insert(id, SummaryRow { title: text(1)?, workspace, running: running && !killed, waiting });
    }
    Ok(out)
}

type SummariesCache = HashMap<PathBuf, (DbStamp, Arc<Summaries>)>;

/// `<root>/conversation_summaries.db`, re-read only when it or its WAL changed: `agy` rewrites a row on every
/// run-state change, and a poll must not read every row for nothing. A root without one reads as empty.
pub fn summaries(root: &Path) -> Result<Arc<Summaries>, String> {
    static CACHE: OnceLock<Mutex<SummariesCache>> = OnceLock::new();
    let db = root.join("conversation_summaries.db");
    if !db.is_file() {
        return Ok(Arc::default());
    }
    let sig = DbStamp::of(&db);
    let cache = CACHE.get_or_init(Default::default);
    if let Some((_, cached)) = cache.lock().unwrap_or_else(PoisonError::into_inner).get(root).filter(|(s, _)| *s == sig) {
        return Ok(cached.clone());
    }
    let read = Arc::new(read_summaries(&db).map_err(|e| format!("{}: {e}", db.display()))?);
    cache.lock().unwrap_or_else(PoisonError::into_inner).insert(root.to_path_buf(), (sig, read.clone()));
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agy::testkit::{temp_root, write_summaries, SummaryFixture};
    use crate::store::agy::stat;
    use crate::store::sqlite::sidecar;

    #[test]
    fn summaries_see_a_commit_that_reuses_the_wal_with_unchanged_mtime() {
        let root = temp_root("summary-wal");
        let id = Uuid::new_v4();
        write_summaries(&root, &[SummaryFixture { id, not_fully_idle: true, ..Default::default() }]);
        let db = root.join("conversation_summaries.db");
        let wal = sidecar(&db, "-wal");
        let writer = rusqlite::Connection::open(&db).unwrap();
        writer
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 UPDATE conversation_summaries SET status = 'CASCADE_RUN_STATUS_RUNNING';
                 PRAGMA wal_checkpoint(RESTART);",
            )
            .unwrap();
        let before = summaries(&root).unwrap();
        assert!(before.rows[&id].running);
        let stamp = (stat(&db), stat(&wal));
        writer.execute("UPDATE conversation_summaries SET status = 'CASCADE_RUN_STATUS_IDLE'", []).unwrap();
        std::fs::File::options().write(true).open(&wal).unwrap().set_modified(stamp.1.unwrap().0).unwrap();
        assert_eq!((stat(&db), stat(&wal)), stamp, "only the WAL index should distinguish the commit");
        let after = summaries(&root).unwrap();
        drop(writer);
        std::fs::remove_dir_all(root).unwrap();
        assert!(after.rows[&id].waiting, "key the summary cache on the committed WAL index header too");
    }
}
