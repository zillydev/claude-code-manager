//! The rows agy adds to a session's `conversations/<id>.db` `steps` table. The hosts layer takes `baseline` (max `idx`)
//! before a host's first prompt is written and reads `steps_after` the newest row it saw on every prompt, block and
//! tool event, to name prompts by their user steps and settle blocks on the answering ones. agy answers a turn that
//! failed upstream with `stopReason: "end_turn"`, so at the turn's end the rows since the turn's baseline say whether
//! the model answered (15, done) or the turn ended on an error (17, or 15 errored). Every read opens the database
//! read-only and fresh, so a WAL agy created mid-turn is seen.

use std::path::{Path, PathBuf};

use ccm_domain::backend::chat::AgyStep;
use claude_code_manager_core::store::agy::{open_db_ro, proto::Message};
use rusqlite::Connection;

use crate::timing;

/// agy's store under a HOME: it reads nothing else, whatever the flags.
pub fn root_in(home: &Path) -> PathBuf {
    home.join(".gemini").join("antigravity-cli")
}

/// A session's database under `root` (`root_in(home)`).
pub fn conversation_db(root: &Path, session: &str) -> PathBuf {
    root.join("conversations").join(format!("{session}.db"))
}

fn open(db: &Path) -> Result<Connection, String> {
    let conn = open_db_ro(db).map_err(|e| format!("{}: {e}", db.display()))?;
    conn.busy_timeout(timing::AGY_DB_BUSY).map_err(|e| e.to_string())?;
    Ok(conn)
}

/// The newest step's `idx` before a prompt; `None` for a session with no steps yet.
pub fn baseline(db: &Path) -> Result<Option<i64>, String> {
    let conn = open(db)?;
    conn.query_row("SELECT max(idx) FROM steps", [], |row| row.get::<_, Option<i64>>(0)).map_err(|e| e.to_string())
}

/// Every row after `baseline` (all rows when `None`), oldest first, with each error row's text decoded.
pub fn steps_after(db: &Path, baseline: Option<i64>) -> Result<Vec<AgyStep>, String> {
    let conn = open(db)?;
    let mut stmt = conn
        .prepare(
            "SELECT idx, step_type, status, error_details, CASE WHEN step_type = 17 THEN step_payload END \
             FROM steps WHERE idx > ?1 ORDER BY idx",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([baseline.unwrap_or(i64::MIN)], |row| {
            let step_type: i64 = row.get(1)?;
            let details: Option<Vec<u8>> = row.get(3)?;
            let payload: Option<Vec<u8>> = row.get(4)?;
            let error = if step_type == AgyStep::ERROR_MESSAGE { payload_error(payload.as_deref()) } else { None };
            Ok(AgyStep { idx: row.get(0)?, step_type, status: row.get(2)?, error: error.or_else(|| details_error(details.as_deref())) })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

/// `step_payload` 24 (error message) → 3 → 2 (the text).
fn payload_error(payload: Option<&[u8]>) -> Option<String> {
    let text = Message::parse(payload?)?.message(24)?.message(3)?.str(2)?.to_string();
    (!text.is_empty()).then_some(text)
}

/// `error_details` 2, or 3 that repeats it, on an errored planner row.
fn details_error(details: Option<&[u8]>) -> Option<String> {
    let msg = Message::parse(details?)?;
    let text = msg.str(2).filter(|s| !s.is_empty()).or_else(|| msg.str(3))?.to_string();
    (!text.is_empty()).then_some(text)
}
