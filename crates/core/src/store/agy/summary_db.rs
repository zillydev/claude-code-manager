//! `conversation_summaries.db`: one row per conversation agy knows, read for discovery's titles and workspaces, the
//! running state, and which subagents of a session still work.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use uuid::Uuid;

use super::{open_db_ro, proto, sidecar, stat, truthy, Stat};

/// A conversation's row in `conversation_summaries.db`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SummaryRow {
    pub title: String,
    /// The first workspace it was opened in.
    pub workspace: Option<String>,
    /// `agy` recorded it as mid-run. A process that died leaves this set.
    pub running: bool,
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
        if let Ok(parent) = Uuid::parse_str(&parent) {
            let (running, killed, not_fully_idle) = (text(3)?.ends_with("RUNNING"), truthy(row.get(7)?), truthy(row.get(8)?));
            out.children.insert(id, ChildRow { parent, running, not_fully_idle, killed });
        }
        if (!app.is_empty() && app != "antigravity-cli") || !parent.is_empty() || nested {
            out.excluded.insert(id);
            continue;
        }
        let workspace = serde_json::from_str::<Vec<String>>(&text(2)?)
            .ok()
            .and_then(|uris| uris.first().and_then(|u| proto::uri_to_path(u)));
        let running = text(3)?.ends_with("RUNNING") && !truthy(row.get(7)?);
        out.rows.insert(id, SummaryRow { title: text(1)?, workspace, running });
    }
    Ok(out)
}

type SummariesCache = HashMap<PathBuf, ((Stat, Stat), Arc<Summaries>)>;

/// `<root>/conversation_summaries.db`, re-read only when it or its WAL changed: `agy` rewrites a row on every
/// run-state change, and a poll must not open SQLite for nothing. A root without one reads as empty.
pub fn summaries(root: &Path) -> Result<Arc<Summaries>, String> {
    static CACHE: OnceLock<Mutex<SummariesCache>> = OnceLock::new();
    let db = root.join("conversation_summaries.db");
    let sig = (stat(&db), stat(&sidecar(&db, "-wal")));
    if sig.0.is_none() {
        return Ok(Arc::default());
    }
    let cache = CACHE.get_or_init(Default::default);
    if let Some((_, cached)) = cache.lock().unwrap_or_else(PoisonError::into_inner).get(root).filter(|(s, _)| *s == sig) {
        return Ok(cached.clone());
    }
    let read = Arc::new(read_summaries(&db).map_err(|e| format!("{}: {e}", db.display()))?);
    cache.lock().unwrap_or_else(PoisonError::into_inner).insert(root.to_path_buf(), (sig, read.clone()));
    Ok(read)
}
