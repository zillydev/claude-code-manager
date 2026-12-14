//! The rows agy adds to a session's `conversations/<id>.db` `steps` table. `Reconciled` takes `baseline` (max `idx`)
//! before a host's first prompt is written and reads `steps_after` the newest row it saw on every prompt, block and
//! tool event, to name prompts by their user steps and settle blocks on the answering ones. agy answers a turn that
//! failed upstream with `stopReason: "end_turn"`, so at the turn's end the rows since the turn's baseline say whether
//! the model answered (15, done) or the turn ended on an error (17, or 15 errored). A user step's words name the steer
//! that wrote it. Every read opens the database read-only and fresh, so a WAL agy created mid-turn is seen.

use std::path::{Path, PathBuf};

use ccm_domain::backend::chat::{AgyStep, StepBlock};
use claude_code_manager_core::store::agy::{open_db_ro, proto::Message, user_text};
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

pub(super) fn answers(step_type: i64) -> bool {
    !matches!(step_type, AgyStep::USER_INPUT | AgyStep::ERROR_MESSAGE | AgyStep::CHECKPOINT | AgyStep::SYSTEM_MESSAGE)
}

/// Check older turns too, without decoding a resumed session's entire transcript.
pub(super) fn answered(db: &Path) -> Result<bool, String> {
    let conn = open(db)?;
    let mut stmt = conn.prepare("SELECT step_type FROM steps WHERE status = ?1").map_err(|e| e.to_string())?;
    let mut rows = stmt.query([AgyStep::STATUS_DONE]).map_err(|e| e.to_string())?;
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        if answers(row.get(0).map_err(|e| e.to_string())?) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A step and, for a user step, what the user sent in it.
pub struct Row {
    pub step: AgyStep,
    pub said: Option<Said>,
}

/// What a prompt says, as its user step holds it: its `words` and how many images it carries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Said {
    pub words: String,
    pub images: usize,
}

/// `text` as a user step's words compare: without the blocks agy wraps a request in, line ends as `\n`, trimmed. agy
/// keeps a prompt's text as sent (`\r\n`, edge spaces), so a prompt and its step compare equal only through this.
pub fn words(text: &str) -> String {
    user_text(&text.replace("\r\n", "\n")).trim().to_owned()
}

/// Every row after `baseline` (all rows when `None`), oldest first, with each error row's text and each planner row's
/// blocks decoded.
pub fn steps_after(db: &Path, baseline: Option<i64>) -> Result<Vec<AgyStep>, String> {
    Ok(rows_after(db, baseline)?.into_iter().map(|r| r.step).collect())
}

/// `steps_after`, each user step with its words.
pub fn rows_after(db: &Path, baseline: Option<i64>) -> Result<Vec<Row>, String> {
    let conn = open(db)?;
    let mut stmt = conn
        .prepare(
            "SELECT idx, step_type, status, error_details, CASE WHEN step_type IN (14, 15, 17) THEN step_payload END \
             FROM steps WHERE idx > ?1 ORDER BY idx",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([baseline.unwrap_or(i64::MIN)], |row| {
            let step_type: i64 = row.get(1)?;
            let details: Option<Vec<u8>> = row.get(3)?;
            let payload: Option<Vec<u8>> = row.get(4)?;
            let error = if step_type == AgyStep::ERROR_MESSAGE { payload_error(payload.as_deref()) } else { None };
            let error = error.or_else(|| details_error(details.as_deref()));
            let holds = if step_type == AgyStep::PLANNER_RESPONSE { planner_blocks(payload.as_deref()) } else { Vec::new() };
            let said = if step_type == AgyStep::USER_INPUT { Some(user_said(payload.as_deref())) } else { None };
            Ok(Row { step: AgyStep { idx: row.get(0)?, step_type, status: row.get(2)?, error, holds }, said })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

/// `step_payload` 20 (planner response): 3 thinking and 1 text, each drawn when it is not blank (as
/// `store::agy::transcript` renders them), then 7[] the calls by their id (1).
fn planner_blocks(payload: Option<&[u8]>) -> Vec<StepBlock> {
    let Some(planner) = payload.and_then(Message::parse).and_then(|m| m.message(20)) else { return Vec::new() };
    let drawn = |number| planner.str(number).is_some_and(|t| !t.trim().is_empty());
    let mut out = Vec::new();
    out.extend(drawn(3).then_some(StepBlock::Thinking));
    out.extend(drawn(1).then_some(StepBlock::Text));
    out.extend(planner.messages(7).map(|c| StepBlock::Call(c.str(1).unwrap_or_default().to_owned())));
    out
}

/// `step_payload` 19 (user input): 2 the text (absent for images alone), 9 one per image.
fn user_said(payload: Option<&[u8]>) -> Said {
    let user = payload.and_then(Message::parse).and_then(|m| m.message(19));
    let words = words(user.as_ref().and_then(|u| u.str(2)).unwrap_or_default());
    Said { words, images: user.map_or(0, |u| u.messages(9).count()) }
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
