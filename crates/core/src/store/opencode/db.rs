//! OpenCode's database as the readers take it: opened read-only, one snapshot at a time, and its rows as they are stored.

use std::collections::HashMap;
use std::io;
use std::path::Path;

use anyhow::{anyhow, Result};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use crate::store::sqlite;

/// The newest of OpenCode's migrations that made something read here.
const NEWEST_READ: &str = "20261029073502_session_time_busy";

/// OpenCode's database read-only, past its WAL only while that is missing or empty: a row in one that can't be read
/// would be missed without a word.
pub(super) fn open(db: &Path) -> rusqlite::Result<Connection> {
    let wal = match std::fs::metadata(sqlite::sidecar(db, "-wal")) {
        Ok(wal) => wal.len() > 0,
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    };
    sqlite::open_ro(db, !wal)
}

/// What `read` finds in one snapshot of `db`, whatever OpenCode writes meanwhile. The connection is closed at once, since
/// one held open keeps OpenCode from emptying its WAL.
pub(super) fn snapshot<T>(db: &Path, read: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
    let run = || {
        let mut conn = open(db)?;
        let tx = conn.transaction()?;
        read(&tx)
    };
    run().map_err(|e| why(db, e))
}

/// Why `db` could not be read: a table or column it lacks tells its age.
fn why(db: &Path, e: rusqlite::Error) -> anyhow::Error {
    use rusqlite::Error::{SqlInputError, SqliteFailure};
    let lacks = match &e {
        SqliteFailure(_, Some(msg)) | SqlInputError { msg, .. } if msg.starts_with("no such") => msg.clone(),
        _ => return anyhow!(e).context(format!("could not read {}", db.display())),
    };
    let migrated = |conn: Connection| conn.query_row("select 1 from migration where id = ?1", [NEWEST_READ], |_| Ok(()));
    match open(db).and_then(migrated) {
        Ok(()) => anyhow!("{} is from an OpenCode this ccm can't read ({lacks})", db.display()),
        Err(_) => anyhow!("{} is from an older OpenCode: open OpenCode once to update it", db.display()),
    }
}

/// The sessions a user can name: with no parent, not archived, and used at least once.
const LISTED: &str = "s.parent_id is null and s.time_archived is null and exists (
    select 1 from session_message m where m.session_id = s.id and m.type in ('user', 'shell', 'skill'))";

/// One session's own row.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Row {
    pub id: String,
    pub forked_from: Option<String>,
    pub directory: String,
    pub title: Option<String>,
    pub version: String,
    /// The model it was last switched to, by any client; none where nobody chose one.
    pub model: Option<String>,
    /// The first message a staged revert takes back: OpenCode deletes it and all after it with the next prompt.
    pub reverted: Option<String>,
    /// Input, output, cache write and cache read over the session's life, a fork's from its own start.
    pub tokens: [u64; 4],
    /// Epoch milliseconds, as every time here: of its first row, of the last change a list sorts by, and of the last
    /// turn's start and end.
    pub created: i64,
    pub updated: i64,
    pub busy: Option<i64>,
    pub idle: Option<i64>,
    /// The number of its newest stored change.
    pub seq: i64,
}

impl Row {
    /// Its name, unless it is the placeholder version 1 gave a session before its first reply.
    pub fn name(&self) -> Option<&str> {
        let placeholder = |t: &str| {
            let made = ["New session - ", "Child session - "].iter().find_map(|head| t.strip_prefix(head));
            made.is_some_and(|at| at.parse::<DateTime<Utc>>().is_ok())
        };
        self.title.as_deref().filter(|t| !t.trim().is_empty() && !placeholder(t))
    }

    /// A turn is open. One whose service was killed stays so until a service resumes it.
    pub fn running(&self) -> bool {
        self.busy > self.idle
    }

    /// When the session last changed: a turn's end moves no `updated`.
    pub fn touched(&self) -> i64 {
        [Some(self.updated), self.busy, self.idle].into_iter().flatten().max().unwrap_or_default()
    }

    /// The `seq` its messages are read below: a staged revert's first message and all after it are taken back.
    pub fn end(&self, conn: &Connection) -> rusqlite::Result<i64> {
        let Some(id) = &self.reverted else { return Ok(i64::MAX) };
        let seq = conn.query_row("select seq from session_message where id = ?1", [id], |r| r.get(0)).optional()?;
        Ok(seq.unwrap_or(i64::MAX))
    }
}

fn rows(conn: &Connection, wanted: &str, params: impl rusqlite::Params) -> rusqlite::Result<Vec<Row>> {
    let sql = format!(
        "select s.id, s.fork_session_id, s.directory, s.title, s.version, json_extract(s.revert, '$.messageID'), s.tokens_input,
            s.tokens_output + s.tokens_reasoning, s.tokens_cache_write, s.tokens_cache_read, s.time_created, s.time_updated,
            s.time_busy, s.time_idle, coalesce(e.seq, -1), s.model
        from session_v2 s left join event_sequence e on e.aggregate_id = s.id where {wanted}"
    );
    let count = |r: &rusqlite::Row<'_>, i: usize| Ok::<_, rusqlite::Error>(u64::try_from(r.get::<_, i64>(i)?).unwrap_or(0));
    conn.prepare(&sql)?
        .query_map(params, |r| {
            Ok(Row {
                id: r.get(0)?,
                forked_from: r.get(1)?,
                directory: r.get(2)?,
                title: r.get(3)?,
                version: r.get(4)?,
                reverted: r.get(5)?,
                tokens: [count(r, 6)?, count(r, 7)?, count(r, 8)?, count(r, 9)?],
                created: r.get(10)?,
                updated: r.get(11)?,
                busy: r.get(12)?,
                idle: r.get(13)?,
                seq: r.get(14)?,
                model: r.get(15)?,
            })
        })?
        .collect()
}

pub(super) fn listed(conn: &Connection) -> rusqlite::Result<Vec<Row>> {
    let mut rows = rows(conn, LISTED, [])?;
    rows.retain(|row| super::is_plain(&row.id));
    Ok(rows)
}

pub(super) fn session(conn: &Connection, id: &str) -> rusqlite::Result<Option<Row>> {
    Ok(rows(conn, "s.id = ?1", [id])?.pop())
}

/// One stored message, an assistant's with its parts.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Message {
    pub id: String,
    pub kind: String,
    pub seq: i64,
    pub created: i64,
    pub data: Value,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Part {
    /// Its place in the message, in the order of arrival.
    pub index: usize,
    pub kind: String,
    pub created: Option<i64>,
    pub data: Value,
}

impl Message {
    /// A fork copied it from its parent, under an id of its own ending in the `seq` it keeps.
    pub fn copied(&self) -> bool {
        self.id.strip_suffix(&self.seq.to_string()).is_some_and(|id| id.ends_with('_'))
    }
}

/// [`Message::copied`] for a query over `session_message m`.
pub(super) const COPIED: &str = "m.id glob '*[_]' || m.seq";

/// Every message of session `id` in order, and how many bytes they are stored in. A message or part that is no JSON is
/// `Null`, so one bad row hides itself alone.
pub(super) fn messages(conn: &Connection, id: &str) -> rusqlite::Result<(Vec<Message>, u64)> {
    let mut bytes = 0;
    let mut json = |text: String| {
        bytes += text.len() as u64;
        serde_json::from_str(&text).unwrap_or(Value::Null)
    };
    let mut parts: HashMap<String, Vec<Part>> = HashMap::new();
    let mut stored = conn.prepare("select message_id, ordinal, type, time_created, data from session_part where session_id = ?1 order by message_id, ordinal")?;
    let mut found = stored.query([id])?;
    while let Some(r) = found.next()? {
        let index = usize::try_from(r.get::<_, i64>(1)?).unwrap_or_default();
        parts.entry(r.get(0)?).or_default().push(Part { index, kind: r.get(2)?, created: r.get(3)?, data: json(r.get(4)?) });
    }
    let mut out = Vec::new();
    let mut stored = conn.prepare("select id, type, seq, time_created, data from session_message where session_id = ?1 order by seq")?;
    let mut found = stored.query([id])?;
    while let Some(r) = found.next()? {
        let (id, mut data): (String, Value) = (r.get(0)?, json(r.get(4)?));
        let mut parts = parts.remove(&id).unwrap_or_default();
        // A session from version 1, or with part rows switched off, holds them inside the message, after any rows.
        if let Some(Value::Array(inline)) = data.get_mut("content").map(Value::take) {
            let next = parts.last().map_or(0, |p| p.index + 1);
            parts.extend(inline.into_iter().enumerate().map(|(i, data)| Part {
                index: next + i,
                kind: data["type"].as_str().unwrap_or_default().to_owned(),
                created: data["time"]["created"].as_i64(),
                data,
            }));
        }
        out.push(Message { id, kind: r.get(1)?, seq: r.get(2)?, created: r.get(3)?, data, parts });
    }
    Ok((out, bytes))
}
