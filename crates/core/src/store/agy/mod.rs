//! Antigravity CLI (`agy`) sessions: a SQLite database per conversation under `<agy_root>/conversations/`, with a
//! JSONL export of its steps under `brain/<uuid>/`. Everything here only reads them, apart from [`fork`] and
//! [`delete`], which write only the fork's files and remove only the deleted session's.

pub mod delete;
pub mod discover;
pub mod fork;
pub mod presence;
pub mod proto;
pub mod tail;
pub mod transcript;

pub use discover::cli_sessions;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Deserialize;
use uuid::Uuid;

use self::proto::Message;
use super::paths;
use crate::session::event::USER_BLOCKING_TOOLS;

/// `steps.step_type` values of `agy` 1.5.15.
pub const USER_INPUT: i64 = 14;
pub const PLANNER_RESPONSE: i64 = 15;
pub const CHECKPOINT: i64 = 23;
pub const BROWSER_SUBAGENT: i64 = 85;
pub const SYSTEM_MESSAGE: i64 = 101;
pub const INVOKE_SUBAGENT: i64 = 127;
pub const GENERIC: i64 = 132;

/// `steps.status` values.
pub const DONE: i64 = 3;
pub const CANCELED: i64 = 6;
pub const ERROR: i64 = 7;

/// `parent_references` field 5 when the reference is a fork's link to its parent.
const REF_FORK: u64 = 2;

/// Namespace of [`agy_step_uuid`]. Bookmarks store the ids it mints, so it never changes.
const AGY_STEP_NS: Uuid = Uuid::from_u128(0x6167_795f_7374_6570_5f6e_735f_6363_6d31);

/// A stable id for step `step_index` of conversation `cid`. `agy` numbers its steps, while
/// bookmarks, search hits and fork points all name a message by uuid.
pub fn agy_step_uuid(cid: Uuid, step_index: u64) -> Uuid {
    Uuid::new_v5(&AGY_STEP_NS, format!("{cid}:{step_index}").as_bytes())
}

/// `<path><suffix>`. SQLite names a database's WAL by appending to the whole file name.
pub fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// One session's files, all derived from its `conversations/<uuid>.db`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFiles {
    pub root: PathBuf,
    pub id: Uuid,
    pub db: PathBuf,
}

impl SessionFiles {
    /// `None` unless `db` is `<agy_root>/conversations/<uuid>.db`.
    pub fn from_db(db: &Path) -> Option<SessionFiles> {
        if db.extension()? != "db" {
            return None;
        }
        let root = paths::agy_root_from_db(db)?;
        let id = Uuid::parse_str(db.file_stem()?.to_str()?).ok()?;
        Some(SessionFiles { root, id, db: db.to_path_buf() })
    }

    /// Another session of the same root.
    pub fn sibling(&self, id: Uuid) -> SessionFiles {
        let db = paths::agy_conversations_dir(&self.root).join(format!("{id}.db"));
        SessionFiles { root: self.root.clone(), id, db }
    }

    pub fn wal(&self) -> PathBuf {
        sidecar(&self.db, "-wal")
    }

    pub fn brain(&self) -> PathBuf {
        self.root.join("brain").join(self.id.to_string())
    }

    fn generated(&self) -> PathBuf {
        self.brain().join(".system_generated")
    }

    pub fn transcript(&self) -> PathBuf {
        self.generated().join("logs").join("transcript_full.jsonl")
    }

    /// A step's whole output, which `agy` writes here once a command it backgrounded finishes.
    pub fn step_output(&self, step_index: u64) -> PathBuf {
        self.generated().join("steps").join(step_index.to_string()).join("output.txt")
    }

    pub fn subagents_dir(&self) -> PathBuf {
        self.generated().join("subagents")
    }

    pub fn presence_lock(&self) -> PathBuf {
        self.root.join("presence").join(format!("{}.lock", self.id))
    }

    pub fn annotation(&self) -> PathBuf {
        self.root.join("annotations").join(format!("{}.pbtxt", self.id))
    }
}

/// A file's modification time and size; `None` when it does not exist.
pub(crate) type Stat = Option<(SystemTime, u64)>;

pub(crate) fn stat(path: &Path) -> Stat {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len()))
}

/// Open one of `agy`'s databases read-only. SQLite would create an empty `-wal` beside one that has none, and fails
/// where it can't, so such a database opens immutable, as does one whose WAL can't be read.
pub fn open_db_ro(db: &Path) -> rusqlite::Result<Connection> {
    if !sidecar(db, "-wal").exists() {
        return open_with(db, true);
    }
    open_with(db, false).or_else(|wal_error| open_with(db, true).map_err(|_| wal_error))
}

fn open_with(db: &Path, immutable: bool) -> rusqlite::Result<Connection> {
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

/// What kind of step a row or line is, for rendering and for whose move it leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    UserInput,
    Planner,
    SystemMessage,
    Checkpoint,
    /// `GENERIC`, and the tool-specific types (`INVOKE_SUBAGENT`, `BROWSER_SUBAGENT`) that
    /// answer a planner's call the same way.
    ToolResult,
}

impl StepKind {
    pub fn of_line(kind: &str) -> StepKind {
        match kind {
            "USER_INPUT" => StepKind::UserInput,
            "PLANNER_RESPONSE" => StepKind::Planner,
            "SYSTEM_MESSAGE" => StepKind::SystemMessage,
            "CHECKPOINT" => StepKind::Checkpoint,
            _ => StepKind::ToolResult,
        }
    }

    pub fn of_db(step_type: i64) -> StepKind {
        match step_type {
            USER_INPUT => StepKind::UserInput,
            PLANNER_RESPONSE => StepKind::Planner,
            SYSTEM_MESSAGE => StepKind::SystemMessage,
            CHECKPOINT => StepKind::Checkpoint,
            _ => StepKind::ToolResult,
        }
    }
}

/// How far along a step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Done,
    Canceled,
    Error,
    /// Still generating, running or waiting.
    Pending,
}

impl Progress {
    pub fn of_line(status: &str) -> Progress {
        match status {
            "DONE" => Progress::Done,
            "CANCELED" => Progress::Canceled,
            "ERROR" => Progress::Error,
            _ => Progress::Pending,
        }
    }

    pub fn of_db(status: i64) -> Progress {
        match status {
            DONE => Progress::Done,
            CANCELED => Progress::Canceled,
            ERROR => Progress::Error,
            _ => Progress::Pending,
        }
    }
}

/// A tool call as the database names it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DbCall {
    pub id: String,
    pub name: String,
}

/// A `steps` row, reduced to what rendering and status read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DbStep {
    pub step_type: i64,
    pub status: i64,
    pub created_at: Option<DateTime<Utc>>,
    /// When the step finished; `None` while it hasn't.
    pub completed_at: Option<DateTime<Utc>>,
    /// The call a tool result answers (`metadata.4`).
    pub call: Option<DbCall>,
    /// A planner response's calls, in `tool_calls` order (`step_payload.20.7`).
    pub calls: Vec<DbCall>,
    pub error: Option<String>,
    /// The run the step belongs to (`metadata.12`): one prompt and everything the agent did for it.
    pub execution: Option<String>,
    /// The conversation and step the step was first written as (`metadata.20`); a fork's copy keeps its source's.
    pub origin: Option<(Uuid, u64)>,
    /// A prompt sent into the reply under way (alt+m) rather than queued for after it (`metadata.33`).
    pub injected: bool,
}

impl DbStep {
    pub fn kind(&self) -> StepKind {
        StepKind::of_db(self.step_type)
    }
}

/// `numeric` columns come back as whichever type the writer stored.
fn truthy(v: rusqlite::types::Value) -> bool {
    use rusqlite::types::Value;
    match v {
        Value::Integer(n) => n != 0,
        Value::Real(f) => f != 0.0,
        Value::Text(t) => t == "1" || t.eq_ignore_ascii_case("true"),
        Value::Null | Value::Blob(_) => false,
    }
}

fn call_of(m: &Message<'_>) -> Option<DbCall> {
    let id = m.str(1)?;
    (!id.is_empty()).then(|| DbCall { id: id.to_string(), name: m.str(2).unwrap_or_default().to_string() })
}

const STEP_COLUMNS: &str =
    "idx, step_type, status, metadata, error_details, CASE WHEN step_type = 15 THEN step_payload END";

fn step_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<(i64, DbStep)> {
    let idx: i64 = row.get(0)?;
    let metadata: Option<Vec<u8>> = row.get(3)?;
    let error_details: Option<Vec<u8>> = row.get(4)?;
    let payload: Option<Vec<u8>> = row.get(5)?;
    let meta = metadata.as_deref().and_then(Message::parse);
    let error = error_details
        .as_deref()
        .and_then(Message::parse)
        .and_then(|m| m.str(2).or_else(|| m.str(3)).map(str::to_string))
        .filter(|e| !e.is_empty());
    let calls = payload
        .as_deref()
        .and_then(Message::parse)
        .and_then(|m| m.message(20))
        .map(|planner| planner.messages(7).filter_map(|c| call_of(&c)).collect())
        .unwrap_or_default();
    let step = DbStep {
        step_type: row.get(1)?,
        status: row.get(2)?,
        created_at: meta.as_ref().and_then(|m| m.timestamp(1)),
        completed_at: meta.as_ref().and_then(|m| m.timestamp(8)),
        call: meta.as_ref().and_then(|m| m.message(4)).and_then(|c| call_of(&c)),
        calls,
        error,
        execution: meta.as_ref().and_then(|m| m.str(12)).filter(|e| !e.is_empty()).map(str::to_string),
        origin: meta
            .as_ref()
            .and_then(|m| m.message(20))
            .and_then(|o| Some((Uuid::parse_str(o.str(4)?).ok()?, o.varint(2).unwrap_or(0)))),
        injected: meta.as_ref().and_then(|m| m.varint(33)) == Some(1),
    };
    Ok((idx, step))
}

/// Every step, by index.
pub fn read_steps(conn: &Connection) -> rusqlite::Result<BTreeMap<u64, DbStep>> {
    let mut stmt = conn.prepare(&format!("SELECT {STEP_COLUMNS} FROM steps ORDER BY idx"))?;
    let rows = stmt.query_map([], step_of)?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (idx, step) = row?;
        if let Ok(idx) = u64::try_from(idx) {
            out.insert(idx, step);
        }
    }
    Ok(out)
}

/// The newest steps, newest first: enough to find the last one that is part of the conversation.
fn read_last_steps(conn: &Connection) -> rusqlite::Result<Vec<DbStep>> {
    let mut stmt = conn.prepare(&format!("SELECT {STEP_COLUMNS} FROM steps ORDER BY idx DESC LIMIT 8"))?;
    let rows = stmt.query_map([], step_of)?;
    rows.map(|r| r.map(|(_, step)| step)).collect()
}

/// What a session's database says about itself, apart from its steps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DbMeta {
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
    /// The session this one was forked from, and the parent's step the fork was cut at.
    pub fork: Option<(Uuid, u64)>,
    /// Spawned by another conversation rather than started or forked by the user.
    pub subagent: bool,
}

pub fn read_meta(conn: &Connection) -> rusqlite::Result<DbMeta> {
    let mut meta = DbMeta::default();
    let blob: Option<Vec<u8>> = conn
        .query_row("SELECT data FROM trajectory_metadata_blob WHERE id = 'main'", [], |r| r.get(0))
        .optional()?
        .flatten();
    if let Some(m) = blob.as_deref().and_then(Message::parse) {
        let workspace = m.message(1);
        let uri = workspace.as_ref().and_then(|w| w.str(1)).filter(|u| !u.is_empty()).or_else(|| m.str(7));
        meta.cwd = uri.and_then(proto::uri_to_path);
        meta.git_branch = workspace
            .as_ref()
            .and_then(|w| w.str(4))
            .filter(|b| !b.is_empty() && *b != "HEAD")
            .map(str::to_string);
    }
    if meta.cwd.is_none() {
        meta.cwd = executor_workspace(conn)?;
    }
    let mut stmt = conn.prepare("SELECT data FROM parent_references ORDER BY idx DESC")?;
    let refs = stmt.query_map([], |r| r.get::<_, Option<Vec<u8>>>(0))?;
    for data in refs {
        let Some(m) = data?.as_deref().and_then(Message::parse).map(|m| (m.varint(5), m.varint(2), m.str(6).map(str::to_string)))
        else {
            continue;
        };
        match m {
            (Some(REF_FORK), step, Some(parent)) if meta.fork.is_none() => {
                meta.fork = Uuid::parse_str(&parent).ok().map(|p| (p, step.unwrap_or(0)));
            }
            (Some(REF_FORK), ..) => {}
            _ => meta.subagent = true,
        }
    }
    Ok(meta)
}

/// The workspace the newest executor ran in (its config, field 10, names it at 12). `agy` 1.5.18 can leave the
/// metadata blob empty and the summary row without a workspace, but each executor still records one.
fn executor_workspace(conn: &Connection) -> rusqlite::Result<Option<String>> {
    let data: Option<Vec<u8>> = conn
        .query_row("SELECT data FROM executor_metadata ORDER BY idx DESC LIMIT 1", [], |r| r.get(0))
        .optional()?
        .flatten();
    let config = data.as_deref().and_then(Message::parse).and_then(|m| m.message(10));
    Ok(config.and_then(|c| c.str(12)).and_then(proto::uri_to_path))
}

/// The directory a session works in, from its database, else its summary row.
pub fn read_cwd(db: &Path) -> Option<String> {
    let files = SessionFiles::from_db(db)?;
    let from_db = open_db_ro(db).and_then(|c| read_meta(&c)).ok().and_then(|m| m.cwd);
    from_db.or_else(|| summaries(&files.root).ok()?.rows.get(&files.id)?.workspace.clone())
}

/// The tool a planner calls to start a subagent. `agy` 1.5.16 answers it with a plain `GENERIC` step, which names
/// the new conversation (`"conversationId"`).
pub const SPAWN_TOOL: &str = "invoke_subagent";

/// The newest step of the conversation, reduced to what decides whose move it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastStep {
    pub kind: StepKind,
    pub progress: Progress,
    /// A planner's calls, or the one call a tool result answers.
    pub tools: Vec<String>,
    pub at: Option<DateTime<Utc>>,
}

impl LastStep {
    /// Whether this step, being the newest, leaves the move with the user: a reply with nothing
    /// left to run, a question put to them, or anything they canceled.
    pub fn hands_turn_to_user(&self) -> bool {
        let asks_user = || self.tools.iter().any(|t| USER_BLOCKING_TOOLS.contains(&tool_name(t)));
        match (self.kind, self.progress) {
            (_, Progress::Canceled) => true,
            (StepKind::Planner, Progress::Error) => true,
            (StepKind::Planner, Progress::Done) => self.tools.is_empty() || asks_user(),
            (StepKind::ToolResult, Progress::Pending) => asks_user(),
            _ => false,
        }
    }

    fn of_db(step: &DbStep) -> LastStep {
        let tools = match step.kind() {
            StepKind::Planner => step.calls.iter().map(|c| c.name.clone()).collect(),
            _ => step.call.iter().map(|c| c.name.clone()).collect(),
        };
        LastStep {
            kind: step.kind(),
            progress: Progress::of_db(step.status),
            tools,
            at: step.completed_at.or(step.created_at),
        }
    }
}

/// The database's newest conversation step. A checkpoint is bookkeeping, not a move.
pub fn last_step(conn: &Connection) -> rusqlite::Result<Option<LastStep>> {
    Ok(read_last_steps(conn)?.iter().find(|s| s.kind() != StepKind::Checkpoint).map(LastStep::of_db))
}

/// A field read as its default when the export holds some other shape there: one odd field must not cost the step.
pub(crate) fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    Ok(serde_json::from_value(serde_json::Value::deserialize(d)?).unwrap_or_default())
}

/// A list whose odd elements read as defaults in place, since a call is paired with its result by position.
pub(crate) fn lenient_each<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let items: Vec<serde_json::Value> = lenient(d)?;
    Ok(items.into_iter().map(|item| serde_json::from_value(item).unwrap_or_default()).collect())
}

/// Media as the paths or URIs listed, bare or inside an object.
fn media_refs<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let items: Vec<serde_json::Value> = lenient(d)?;
    let named = |item: &serde_json::Value| ["path", "uri"].iter().find_map(|k| item.get(k)?.as_str().map(str::to_string));
    Ok(items
        .into_iter()
        .filter_map(|item| match item {
            serde_json::Value::String(s) => Some(s),
            other => named(&other),
        })
        .collect())
}

/// One line of `transcript_full.jsonl`: a step as `agy` exports it.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StepLine {
    pub step_index: u64,
    #[serde(default, deserialize_with = "lenient")]
    pub source: String,
    #[serde(rename = "type", default, deserialize_with = "lenient")]
    pub kind: String,
    #[serde(default, deserialize_with = "lenient")]
    pub status: String,
    #[serde(default, deserialize_with = "lenient")]
    pub created_at: Option<DateTime<Utc>>,
    #[serde(default, deserialize_with = "lenient")]
    pub content: String,
    #[serde(default, deserialize_with = "lenient")]
    pub thinking: String,
    #[serde(default, deserialize_with = "lenient")]
    pub model: String,
    #[serde(default, deserialize_with = "lenient")]
    pub input_tokens: u64,
    #[serde(default, deserialize_with = "lenient")]
    pub cache_read_tokens: u64,
    #[serde(default, deserialize_with = "lenient")]
    pub output_tokens: u64,
    #[serde(default, deserialize_with = "lenient_each")]
    pub tool_calls: Vec<ToolCallLine>,
    #[serde(default, deserialize_with = "lenient")]
    pub error: Option<String>,
    #[serde(default, deserialize_with = "media_refs")]
    pub media: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ToolCallLine {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub args: serde_json::Value,
}

impl StepLine {
    pub fn step_kind(&self) -> StepKind {
        StepKind::of_line(&self.kind)
    }
}

/// Call `each` with every whole line of the export, in file order. A last line still being written
/// is left for the next read. Returns the bytes consumed.
pub(crate) fn for_each_line<'de, T: Deserialize<'de>>(
    buf: &'de [u8],
    mut each: impl FnMut(T),
) -> u64 {
    let mut consumed = 0usize;
    for line in buf.split_inclusive(|b| *b == b'\n') {
        let whole = line.ends_with(b"\n");
        let text = line.trim_ascii();
        if !text.is_empty() {
            match serde_json::from_slice::<T>(text) {
                Ok(v) => each(v),
                Err(_) if !whole => break,
                Err(_) => {}
            }
        }
        consumed += line.len();
    }
    consumed as u64
}

/// A tool's name as the rest of the app knows it: `agy` prefixes some with their API namespace.
pub fn tool_name(name: &str) -> &str {
    name.strip_prefix("default_api:").unwrap_or(name)
}

const ENVELOPE: [(&str, &str); 2] = [
    ("<ADDITIONAL_METADATA>", "</ADDITIONAL_METADATA>"),
    ("<USER_SETTINGS_CHANGE>", "</USER_SETTINGS_CHANGE>"),
];

/// The prompt as the user typed it, out of the envelope `agy` stores around it. Empty for a step
/// that only records a settings change.
pub fn user_text(content: &str) -> &str {
    let mut text = content.trim();
    // Only blocks around the request: the same words inside it are the user's own.
    loop {
        let before = text;
        for (open, close) in ENVELOPE {
            if let Some(rest) = text.strip_suffix(close) {
                if let Some(start) = rest.rfind(open) {
                    text = text[..start].trim_end();
                }
            }
            if let Some(rest) = text.strip_prefix(open) {
                if let Some(end) = rest.find(close) {
                    text = rest[end + close.len()..].trim_start();
                }
            }
        }
        if text == before {
            break;
        }
    }
    text.strip_prefix("<USER_REQUEST>")
        .and_then(|t| t.strip_suffix("</USER_REQUEST>"))
        .map_or(text, str::trim)
}

/// A user step's text when it is a prompt the user typed, as opposed to a slash command.
pub fn typed_prompt(content: &str) -> Option<&str> {
    let text = user_text(content);
    (!text.is_empty() && !text.starts_with('/')).then_some(text)
}

/// A model id split from the reasoning effort `agy` appends to it.
pub fn split_model_effort(model: &str) -> (&str, Option<&str>) {
    for effort in ["low", "medium", "high", "xhigh", "max"] {
        if let Some(base) = model.strip_suffix(effort).and_then(|m| m.strip_suffix('-')) {
            if !base.is_empty() {
                return (base, Some(effort));
            }
        }
    }
    (model, None)
}

/// A tool result without the `Created At:` / `Completed At:` lines `agy` puts above it, which it
/// sometimes writes twice over.
pub fn strip_step_timestamps(content: &str) -> &str {
    let mut rest = content;
    loop {
        let line_end = rest.find('\n').map_or(rest.len(), |i| i + 1);
        let line = rest[..line_end].trim();
        if !line.starts_with("Created At:") && !line.starts_with("Completed At:") {
            return rest;
        }
        rest = &rest[line_end..];
    }
}

/// The `title:"…"` of an `annotations/<uuid>.pbtxt`, which `/rename` writes.
pub fn annotation_title(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let quoted = text.lines().find_map(|l| l.trim().strip_prefix("title:"))?.trim();
    let inner = quoted.strip_prefix('"')?.strip_suffix('"')?;
    let title = unescape_textproto(inner);
    (!title.trim().is_empty()).then_some(title)
}

fn unescape_textproto(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'\\' || i + 1 >= bytes.len() {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        i += 1;
        match bytes[i] {
            b'n' => out.push(b'\n'),
            b't' => out.push(b'\t'),
            b'r' => out.push(b'\r'),
            b'0'..=b'7' => {
                let digits = bytes[i..].iter().take(3).take_while(|b| (b'0'..=b'7').contains(b)).count();
                let value = bytes[i..i + digits].iter().fold(0u32, |v, b| v * 8 + u32::from(b - b'0'));
                out.push(value as u8);
                i += digits - 1;
            }
            b'x' => {
                let hex: Vec<u32> = bytes[i + 1..].iter().take(2).map_while(|b| (*b as char).to_digit(16)).collect();
                out.push(hex.iter().fold(0u32, |v, d| v * 16 + d) as u8);
                i += hex.len();
            }
            other => out.push(other),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What conversation `id` is called: its summary row's title (`agy`'s generated one, or a `/rename`), else its rename's
/// annotation, else its nearest ancestor's name. `agy` never titles a fork made in the app, and a Claude Code fork keeps
/// its parent's `ai-title` by copying it, so a fork goes by its family's name. `parent_of` answers a fork's parent.
pub fn conversation_name(
    root: &Path,
    rows: &HashMap<Uuid, SummaryRow>,
    id: Uuid,
    mut parent_of: impl FnMut(Uuid) -> Option<Uuid>,
) -> Option<String> {
    let mut at = id;
    // A bound no real family reaches: a corrupt parent link must not loop forever.
    for _ in 0..64 {
        let row = rows.get(&at).map(|r| r.title.trim()).filter(|t| !t.is_empty()).map(str::to_string);
        let own = row.or_else(|| annotation_title(&root.join("annotations").join(format!("{at}.pbtxt"))));
        if own.is_some() {
            return own;
        }
        at = parent_of(at)?;
    }
    None
}

/// [`conversation_name`], following each fork link through that conversation's own database.
pub fn conversation_name_on_disk(root: &Path, rows: &HashMap<Uuid, SummaryRow>, id: Uuid) -> Option<String> {
    conversation_name(root, rows, id, |at| {
        let db = paths::agy_conversations_dir(root).join(format!("{at}.db"));
        open_db_ro(&db).and_then(|c| read_meta(&c)).ok()?.fork.map(|f| f.0)
    })
}

/// A session's title on one line, untruncated: its name (see [`conversation_name`]), else its latest prompt.
pub fn pick_title(name: Option<&str>, latest_prompt: Option<&str>) -> String {
    let title = [name, latest_prompt].into_iter().flatten().map(str::trim).find(|t| !t.is_empty());
    crate::session::summary::one_line(title.unwrap_or("(untitled)"))
}

/// A conversation's row in `conversation_summaries.db`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SummaryRow {
    pub title: String,
    /// The first workspace it was opened in.
    pub workspace: Option<String>,
    /// `agy` recorded it as mid-run. A process that died leaves this set.
    pub running: bool,
}

/// `conversation_summaries.db`, as far as discovery and status read it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summaries {
    /// The conversations `agy` itself started in a terminal.
    pub rows: HashMap<Uuid, SummaryRow>,
    /// Conversations that are not sessions to list: the desktop app's, and subagents'.
    pub excluded: HashSet<Uuid>,
}

fn read_summaries(db: &Path) -> rusqlite::Result<Summaries> {
    let conn = open_db_ro(db)?;
    let mut stmt = conn.prepare(
        "SELECT conversation_id, title, workspace_uris, status, app_data_dir, parent_conversation_id, nesting_depth, killed \
         FROM conversation_summaries",
    )?;
    let mut out = Summaries::default();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let Some(id) = row.get::<_, Option<String>>(0)?.and_then(|s| Uuid::parse_str(&s).ok()) else { continue };
        let text = |i: usize| row.get::<_, Option<String>>(i).map(Option::unwrap_or_default);
        let (app, parent) = (text(4)?, text(5)?);
        let nested = row.get::<_, Option<i64>>(6)?.unwrap_or(0) > 0;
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
    if let Some((_, cached)) = cache.lock().unwrap().get(root).filter(|(s, _)| *s == sig) {
        return Ok(cached.clone());
    }
    let read = Arc::new(read_summaries(&db).map_err(|e| format!("{}: {e}", db.display()))?);
    cache.lock().unwrap().insert(root.to_path_buf(), (sig, read.clone()));
    Ok(read)
}

#[cfg(any(test, feature = "testkit"))]
pub mod testkit;

#[cfg(test)]
mod tests {
    use super::testkit::*;
    use super::*;

    #[test]
    fn a_step_id_is_stable_and_unique_per_conversation_and_step() {
        let a = Uuid::parse_str("f0abcd19-caa0-43bf-b141-b3187605af88").unwrap();
        let b = Uuid::parse_str("bbbc2ffd-184a-462a-92de-d549bc3d590c").unwrap();
        assert_eq!(agy_step_uuid(a, 7), agy_step_uuid(a, 7));
        assert_ne!(agy_step_uuid(a, 7), agy_step_uuid(a, 8));
        assert_ne!(agy_step_uuid(a, 7), agy_step_uuid(b, 7));
        // Bookmarks persist these, so the mapping itself is pinned.
        assert_eq!(agy_step_uuid(a, 0).to_string(), "71a8dd34-0c4d-5b0d-bd17-c1aa78de2940");
    }

    #[test]
    fn session_files_derive_only_from_a_db_under_conversations() {
        let id = "11111111-2222-3333-4444-555555555555";
        let files = SessionFiles::from_db(Path::new(&format!("/r/conversations/{id}.db"))).unwrap();
        assert_eq!(files.root, PathBuf::from("/r"));
        assert_eq!(files.wal(), PathBuf::from(format!("/r/conversations/{id}.db-wal")));
        assert_eq!(
            files.transcript(),
            PathBuf::from(format!("/r/brain/{id}/.system_generated/logs/transcript_full.jsonl"))
        );
        assert_eq!(files.step_output(12), PathBuf::from(format!("/r/brain/{id}/.system_generated/steps/12/output.txt")));
        assert_eq!(files.presence_lock(), PathBuf::from(format!("/r/presence/{id}.lock")));
        assert_eq!(files.annotation(), PathBuf::from(format!("/r/annotations/{id}.pbtxt")));
        assert_eq!(SessionFiles::from_db(Path::new(&format!("/tmp/{id}.db"))), None);
        assert_eq!(SessionFiles::from_db(Path::new("/r/conversations/notes.db")), None);
        assert_eq!(SessionFiles::from_db(Path::new(&format!("/r/conversations/{id}.db-wal"))), None);
    }

    #[test]
    fn the_prompt_comes_out_of_its_envelope() {
        let wrapped = "<USER_REQUEST>\nfix the test\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: 2026-11-24T15:56:17+05:30.\n</ADDITIONAL_METADATA>\n<USER_SETTINGS_CHANGE>\nThe user changed setting `Model Selection`.\n</USER_SETTINGS_CHANGE>";
        assert_eq!(user_text(wrapped), "fix the test");
        assert_eq!(user_text("plain prompt"), "plain prompt");
        assert_eq!(user_text("<ADDITIONAL_METADATA>\nx\n</ADDITIONAL_METADATA>\n<USER_REQUEST>\nfirst\n</USER_REQUEST>"), "first");
        // A settings change with no request shows nothing.
        assert_eq!(user_text("<USER_SETTINGS_CHANGE>\nchanged\n</USER_SETTINGS_CHANGE>\n<ADDITIONAL_METADATA>\nt\n</ADDITIONAL_METADATA>"), "");
        // The user's own mention of a tag is their text, not an envelope.
        let quoting = "<USER_REQUEST>\nwhat is <ADDITIONAL_METADATA>x</ADDITIONAL_METADATA> for?\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nt\n</ADDITIONAL_METADATA>";
        assert_eq!(user_text(quoting), "what is <ADDITIONAL_METADATA>x</ADDITIONAL_METADATA> for?");
        assert_eq!(typed_prompt("<USER_REQUEST>\n/rename new name\n</USER_REQUEST>"), None);
        assert_eq!(typed_prompt(wrapped), Some("fix the test"));
    }

    #[test]
    fn a_step_survives_a_field_of_an_unexpected_shape() {
        let line = r#"{"step_index":4,"type":"PLANNER_RESPONSE","status":"DONE","created_at":"yesterday","content":null,"input_tokens":"many","cache_read_tokens":12.5,"output_tokens":7,"tool_calls":[{"name":"read_file","args":{"Path":"/a"}},"odd",{"name":"run_command"}],"media":["/a.png",{"uri":"file:///b.png"},{"other":1},3],"error":{"code":1}}"#;
        let step: StepLine = serde_json::from_str(line).unwrap();
        assert_eq!((step.step_index, step.step_kind(), step.status.as_str()), (4, StepKind::Planner, "DONE"));
        assert_eq!((step.created_at, step.content.as_str(), step.error), (None, "", None));
        assert_eq!((step.input_tokens, step.cache_read_tokens, step.output_tokens), (0, 0, 7));
        let calls: Vec<&str> = step.tool_calls.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(calls, vec!["read_file", "", "run_command"], "an odd call keeps its place: results pair by position");
        assert_eq!(step.media, vec!["/a.png", "file:///b.png"]);
        // Without an index it is not a step.
        assert!(serde_json::from_str::<StepLine>(r#"{"type":"USER_INPUT"}"#).is_err());
    }

    #[test]
    fn a_model_id_gives_up_its_effort_suffix() {
        assert_eq!(split_model_effort("gemini-4-neon-high"), ("gemini-4-neon", Some("high")));
        assert_eq!(split_model_effort("gemini-4-neon-xhigh"), ("gemini-4-neon", Some("xhigh")));
        assert_eq!(split_model_effort("claude-opus-5-max"), ("claude-opus-5", Some("max")));
        assert_eq!(split_model_effort("gemini-4-neon"), ("gemini-4-neon", None));
        assert_eq!(split_model_effort("high"), ("high", None));
        assert_eq!(split_model_effort(""), ("", None));
    }

    #[test]
    fn a_result_loses_its_stacked_timestamp_headers() {
        let twice = "Created At: 2026-11-24T15:56:27+05:30\nCompleted At: 2026-11-24T15:56:29+05:30\nCreated At: 2026-11-24T15:56:27+05:30\nCompleted At: 2026-11-24T15:56:29+05:30\nShowing lines 1-2\n1: a";
        assert_eq!(strip_step_timestamps(twice), "Showing lines 1-2\n1: a");
        assert_eq!(strip_step_timestamps("no header\nCreated At: kept"), "no header\nCreated At: kept");
        assert_eq!(strip_step_timestamps("Created At: x\n"), "");
        assert_eq!(strip_step_timestamps(""), "");
    }

    #[test]
    fn a_rename_annotation_gives_its_title() {
        let dir = temp_root("annotation");
        let path = dir.join("a.pbtxt");
        std::fs::write(&path, "title:\"Antigravity-cli And Transcript Rendering\"\n").unwrap();
        assert_eq!(annotation_title(&path).as_deref(), Some("Antigravity-cli And Transcript Rendering"));
        std::fs::write(&path, "title: \"say \\\"hi\\\" \\303\\251\\n\"\n").unwrap();
        assert_eq!(annotation_title(&path).as_deref(), Some("say \"hi\" é\n"));
        std::fs::write(&path, "title:\"\"\n").unwrap();
        assert_eq!(annotation_title(&path), None);
        assert_eq!(annotation_title(&dir.join("missing.pbtxt")), None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_title_is_the_name_else_the_latest_prompt() {
        assert_eq!(pick_title(Some("Named"), Some("prompt")), "Named");
        assert_eq!(pick_title(Some("  "), Some("prompt")), "prompt");
        assert_eq!(pick_title(None, Some("the\nprompt")), "the prompt");
        assert_eq!(pick_title(None, None), "(untitled)");
        assert_eq!(pick_title(None, Some(&"x".repeat(200))).chars().count(), 200, "the header shows it whole");
    }

    fn last(kind: StepKind, progress: Progress, tools: &[&str]) -> bool {
        LastStep { kind, progress, tools: tools.iter().map(|t| t.to_string()).collect(), at: None }.hands_turn_to_user()
    }

    #[test]
    fn the_newest_step_says_whose_move_it_is() {
        use Progress::*;
        use StepKind::*;
        assert!(last(Planner, Done, &[]), "a reply with nothing left to run");
        assert!(!last(Planner, Done, &["run_command"]), "a call still to run");
        assert!(last(Planner, Done, &["read_file", "default_api:ask_question"]), "a question put to the user");
        assert!(last(Planner, Error, &["run_command"]));
        assert!(!last(Planner, Pending, &[]), "still generating");
        assert!(last(Planner, Canceled, &[]));
        assert!(!last(ToolResult, Done, &["run_command"]), "the planner answers a result");
        assert!(!last(ToolResult, Error, &["run_command"]));
        assert!(!last(ToolResult, Pending, &["run_command"]), "a command still running");
        assert!(last(ToolResult, Pending, &["ask_question"]), "a question waiting on its answer");
        assert!(last(ToolResult, Canceled, &["run_command"]), "Esc on a running command");
        assert!(!last(UserInput, Done, &[]));
        assert!(!last(SystemMessage, Done, &[]));
    }

    #[test]
    fn the_database_is_read_without_leaving_files_beside_it() {
        let root = temp_root("ro-open");
        let cid = Uuid::new_v4();
        let mut s = Fixture::new(&root, cid, "/work/app");
        s.user("hello").planner("hi", &[]);
        let files = s.write();
        let listing = || {
            let mut names: Vec<String> =
                std::fs::read_dir(root.join("conversations")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            names
        };
        let before = listing();
        assert_eq!(before, vec![format!("{cid}.db")], "a cleanly closed database has no WAL");
        let conn = open_db_ro(&files.db).unwrap();
        assert_eq!(read_steps(&conn).unwrap().len(), 2);
        assert!(conn.execute("DELETE FROM steps", []).is_err(), "the connection can't write");
        drop(conn);
        assert_eq!(listing(), before);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_live_wal_is_read_through() {
        let root = temp_root("wal-open");
        let cid = Uuid::new_v4();
        let mut s = Fixture::new(&root, cid, "/work/app");
        s.user("hello");
        let files = s.write();
        // A writer that is still connected: its newest step exists only in the WAL.
        let writer = Connection::open(&files.db).unwrap();
        writer.pragma_update(None, "journal_mode", "WAL").unwrap();
        writer.execute("INSERT INTO steps (idx, step_type, status) VALUES (1, 15, 3)", []).unwrap();
        assert!(files.wal().exists());
        let conn = open_db_ro(&files.db).unwrap();
        assert_eq!(read_steps(&conn).unwrap().keys().copied().collect::<Vec<_>>(), vec![0, 1]);
        drop(conn);
        drop(writer);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn metadata_names_the_workspace_and_the_fork_parent() {
        let root = temp_root("meta");
        let (parent, child, sub) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let mut a = Fixture::new(&root, parent, "/work/my app");
        a.git_branch = Some("feat/x".into());
        a.user("hello");
        let conn = open_db_ro(&a.write().db).unwrap();
        assert_eq!(
            read_meta(&conn).unwrap(),
            DbMeta { cwd: Some("/work/my app".into()), git_branch: Some("feat/x".into()), fork: None, subagent: false }
        );

        // A fork of a fork lists its grandparent first; the newest reference is the parent.
        let mut b = Fixture::new(&root, child, "/work/my app");
        b.git_branch = Some("HEAD".into());
        b.parents = vec![(Uuid::new_v4(), 2, REF_FORK), (parent, 7, REF_FORK)];
        b.user("hello");
        let meta = read_meta(&open_db_ro(&b.write().db).unwrap()).unwrap();
        assert_eq!(meta.fork, Some((parent, 7)));
        assert_eq!(meta.git_branch, None, "a detached HEAD is no branch");
        assert!(!meta.subagent);

        let mut c = Fixture::new(&root, sub, "/work/my app");
        c.parents = vec![(parent, 4, 1)];
        c.user("subagent prompt");
        let meta = read_meta(&open_db_ro(&c.write().db).unwrap()).unwrap();
        assert!(meta.subagent);
        assert_eq!(meta.fork, None);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_last_step_skips_a_checkpoint_and_dates_from_completion() {
        let root = temp_root("last-step");
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("go").planner("done", &[]).checkpoint("summary so far");
        let conn = open_db_ro(&s.write().db).unwrap();
        let last = last_step(&conn).unwrap().unwrap();
        assert_eq!(last.kind, StepKind::Planner);
        assert!(last.hands_turn_to_user());
        // The fixture finishes each step two seconds after creating it.
        assert_eq!(last.at, Some(s.created_at(1) + chrono::Duration::seconds(2)));

        let mut empty = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        assert_eq!(last_step(&open_db_ro(&empty.write().db).unwrap()).unwrap(), None);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn summaries_keep_cli_sessions_and_name_the_rest_as_excluded() {
        let root = temp_root("summaries");
        let (cli, desktop, sub, nested) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        write_summaries(
            &root,
            &[
                SummaryFixture { id: cli, title: "Renamed", workspace: "/work/my app", status: "CASCADE_RUN_STATUS_RUNNING", ..Default::default() },
                SummaryFixture { id: desktop, app_data_dir: "antigravity", ..Default::default() },
                SummaryFixture { id: sub, parent: Some(cli), ..Default::default() },
                SummaryFixture { id: nested, nesting_depth: 1, ..Default::default() },
            ],
        );
        let s = summaries(&root).unwrap();
        assert_eq!(
            s.rows.get(&cli),
            Some(&SummaryRow { title: "Renamed".into(), workspace: Some("/work/my app".into()), running: true })
        );
        assert_eq!(s.rows.len(), 1);
        assert_eq!(s.excluded, HashSet::from([desktop, sub, nested]));
        assert!(Arc::ptr_eq(&s, &summaries(&root).unwrap()), "unchanged files are not re-read");

        // A root with no summaries database is a root with none, not an error.
        assert_eq!(*summaries(&root.join("nope")).unwrap(), Summaries::default());
        std::fs::remove_dir_all(&root).ok();
    }
}
