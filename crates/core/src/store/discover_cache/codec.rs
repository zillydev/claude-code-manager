//! A [`CachedFile`] as a `claude_files` row. Summaries are columns rather than JSON, so a warm start in an
//! unoptimised build runs no JSON parser; uuids and tool counts are packed blobs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::types::Value;
use uuid::Uuid;

use super::{CachedFile, Stamp};
use crate::session::summary::SessionSummary;
use crate::store::lineage::SessionUuids;
use crate::store::Provider;

/// The columns [`encode`] fills and [`decode`] reads, in that order.
pub(super) const COLUMNS: &str = "path, projects, size, mtime_ns, project_label, cwd, git_branch, title, latest_prompt, \
     last_event_ns, awaiting_input, total_tokens, forked_from, forked_from_message, fork_boundary, fork_label, head, \
     uuids, tools";
pub(super) const COLUMN_COUNT: usize = 19;

/// Nanoseconds from the epoch, negative before it; `None` when that does not fit an `i64`.
pub(super) fn to_ns(t: SystemTime) -> Option<i64> {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_nanos()).ok(),
        Err(e) => i64::try_from(e.duration().as_nanos()).ok().map(|n| -n),
    }
}

pub(super) fn from_ns(ns: i64) -> SystemTime {
    let d = Duration::from_nanos(ns.unsigned_abs());
    if ns >= 0 {
        UNIX_EPOCH + d
    } else {
        UNIX_EPOCH - d
    }
}

fn text(s: &Option<String>) -> Value {
    s.clone().map_or(Value::Null, Value::Text)
}

/// `[u32 LE name length][name][u64 LE count]` per tool, by name so equal maps encode equally.
fn tools_blob(tools: &HashMap<String, usize>) -> Vec<u8> {
    let mut names: Vec<(&String, &usize)> = tools.iter().collect();
    names.sort();
    let mut out = Vec::new();
    for (name, n) in names {
        out.extend_from_slice(&(name.len() as u32).to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&(*n as u64).to_le_bytes());
    }
    out
}

fn tools_of(mut blob: &[u8]) -> Option<HashMap<String, usize>> {
    let mut tools = HashMap::new();
    while !blob.is_empty() {
        let (len, rest) = blob.split_first_chunk::<4>()?;
        let len = u32::from_le_bytes(*len) as usize;
        let name = std::str::from_utf8(rest.get(..len)?).ok()?;
        let (n, rest) = rest[len..].split_first_chunk::<8>()?;
        tools.insert(name.to_string(), usize::try_from(u64::from_le_bytes(*n)).ok()?);
        blob = rest;
    }
    Some(tools)
}

/// Each uuid's 16 bytes, which are its `u128` big-endian. Lineage needs them sorted and deduplicated, as
/// `SessionUuids::new` leaves them, so a blob that is not is no row.
fn uuids_of(blob: &[u8]) -> Option<Box<[u128]>> {
    if !blob.len().is_multiple_of(16) {
        return None;
    }
    let uuids: Box<[u128]> = blob.chunks_exact(16).map(|c| u128::from_be_bytes(c.try_into().expect("16-byte chunk"))).collect();
    uuids.windows(2).all(|w| w[0] < w[1]).then_some(uuids)
}

/// The row for `path`, or `None` for one that can only be cached in memory (a path that is not UTF-8, or a time
/// out of range).
pub(super) fn encode(path: &Path, f: &CachedFile) -> Option<[Value; COLUMN_COUNT]> {
    // Every field named, so a new one fails to compile until it is stored or rebuilt on decode.
    let SessionSummary {
        id: _,
        file_path: _,
        project_label,
        cwd,
        git_branch,
        title,
        latest_prompt,
        mtime: _,
        last_event_at,
        awaiting_input,
        total_tokens,
        forked_from,
        copied_from: _,
        copied_overlap: _,
        forked_from_message,
        copied_from_message: _,
        fork_boundary,
        fork_label,
        provider: _,
    } = &f.summary;
    let projects = path.parent()?.parent()?.to_str()?;
    let last_event = match last_event_at {
        Some(t) => Value::Integer(to_ns(*t)?),
        None => Value::Null,
    };
    let uuids: Vec<u8> = f.uuids.uuids.iter().flat_map(|u| u.to_be_bytes()).collect();
    Some([
        Value::Text(path.to_str()?.to_string()),
        Value::Text(projects.to_string()),
        Value::Integer(f.stamp.len as i64),
        Value::Integer(to_ns(f.stamp.mtime)?),
        Value::Text(project_label.clone()),
        text(cwd),
        text(git_branch),
        Value::Text(title.clone()),
        text(latest_prompt),
        last_event,
        Value::Integer(i64::from(*awaiting_input)),
        Value::Integer(*total_tokens as i64),
        text(forked_from),
        text(forked_from_message),
        text(fork_boundary),
        text(fork_label),
        f.uuids.head.map_or(Value::Null, |h| Value::Blob(h.as_bytes().to_vec())),
        Value::Blob(uuids),
        Value::Blob(tools_blob(&f.tools)),
    ])
}

/// A row read with [`COLUMNS`]: its path, and its entry unless the row is damaged (a column of the wrong type or
/// size), which only that row's file pays for with a parse.
pub(super) fn decode(row: &rusqlite::Row<'_>) -> rusqlite::Result<(PathBuf, Option<CachedFile>)> {
    let path = PathBuf::from(row.get::<_, String>(0)?);
    let entry = entry(row, &path).ok().flatten();
    Ok((path, entry))
}

fn entry(row: &rusqlite::Row<'_>, path: &Path) -> rusqlite::Result<Option<CachedFile>> {
    let id = path.file_stem().and_then(|s| s.to_str()).and_then(|s| Uuid::parse_str(s).ok());
    let head: Option<Vec<u8>> = row.get(16)?;
    let head = match head {
        None => Some(None),
        Some(b) => Uuid::from_slice(&b).ok().map(Some),
    };
    let uuids = uuids_of(row.get_ref(17)?.as_blob()?);
    let tools = tools_of(row.get_ref(18)?.as_blob()?);
    let (Some(id), Some(head), Some(uuids), Some(tools)) = (id, head, uuids, tools) else {
        return Ok(None);
    };
    let mtime = from_ns(row.get(3)?);
    let forked_from: Option<String> = row.get(12)?;
    let summary = SessionSummary {
        id,
        file_path: path.to_path_buf(),
        project_label: row.get(4)?,
        cwd: row.get(5)?,
        git_branch: row.get(6)?,
        title: row.get(7)?,
        latest_prompt: row.get(8)?,
        mtime,
        last_event_at: row.get::<_, Option<i64>>(9)?.map(from_ns),
        awaiting_input: row.get::<_, i64>(10)? != 0,
        total_tokens: row.get::<_, i64>(11)? as u64,
        forked_from: forked_from.clone(),
        copied_from: None,
        copied_overlap: None,
        forked_from_message: row.get(13)?,
        copied_from_message: None,
        fork_boundary: row.get(14)?,
        fork_label: row.get(15)?,
        provider: Provider::Claude,
    };
    let uuids = SessionUuids { id, head, uuids, forked: forked_from.is_some() };
    let stamp = Stamp { len: row.get::<_, i64>(2)? as u64, mtime };
    Ok(Some(CachedFile { stamp, summary, uuids, tools }))
}
