//! A [`CachedFile`] as a `claude_files` row. Summaries are columns rather than JSON, so a warm start in an
//! unoptimised build runs no JSON parser; uuids and tool counts are packed blobs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::types::Value;
use uuid::Uuid;

use super::{CachedFile, Stamp};
use crate::session::summary::SessionSummary;
use crate::store::lineage::{DerivedFork, SessionUuids};
use crate::store::Provider;

/// The columns [`encode`] fills and [`decode`] reads, in that order.
pub(super) const COLUMNS: &str = "path, projects, size, mtime_ns, project_label, cwd, git_branch, title, latest_prompt, \
     last_event_ns, awaiting_input, total_tokens, forked_from, forked_from_message, fork_boundary, fork_label, head, \
     uuids, tools, derived, model, effort, generated_title";
pub(super) const COLUMN_COUNT: usize = 23;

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

/// The parent's 16 bytes, `[u32 LE copied_through + 1]` (0 for none), `[u32 LE count]` and each message's 16 bytes,
/// then per label run `[u32 LE from]` and a flag byte, with `[u32 LE length][label]` after a flag of 1.
fn derived_blob(d: &DerivedFork) -> Vec<u8> {
    let mut out = d.parent.as_bytes().to_vec();
    out.extend_from_slice(&d.copied_through.map_or(0, |i| i.saturating_add(1)).to_le_bytes());
    out.extend_from_slice(&(d.messages.len() as u32).to_le_bytes());
    for m in &d.messages {
        out.extend_from_slice(m.as_bytes());
    }
    for (from, label) in &d.labels {
        out.extend_from_slice(&from.to_le_bytes());
        out.push(u8::from(label.is_some()));
        if let Some(label) = label {
            out.extend_from_slice(&(label.len() as u32).to_le_bytes());
            out.extend_from_slice(label.as_bytes());
        }
    }
    out
}

fn derived_of(blob: &[u8]) -> Option<DerivedFork> {
    let (parent, rest) = blob.split_first_chunk::<16>()?;
    let (copied, rest) = rest.split_first_chunk::<4>()?;
    let copied_through = u32::from_le_bytes(*copied).checked_sub(1);
    let (count, rest) = rest.split_first_chunk::<4>()?;
    let (messages, mut rest) = rest.split_at_checked(u32::from_le_bytes(*count) as usize * 16)?;
    let messages = messages.as_chunks::<16>().0.iter().map(|m| Uuid::from_bytes(*m)).collect();
    let mut labels = Vec::new();
    while !rest.is_empty() {
        let (from, r) = rest.split_first_chunk::<4>()?;
        let (&flag, mut r) = r.split_first()?;
        let mut label = None;
        if flag == 1 {
            let (len, after) = r.split_first_chunk::<4>()?;
            let (text, after) = after.split_at_checked(u32::from_le_bytes(*len) as usize)?;
            label = Some(std::str::from_utf8(text).ok()?.to_owned());
            r = after;
        }
        labels.push((u32::from_le_bytes(*from), label));
        rest = r;
    }
    Some(DerivedFork { parent: Uuid::from_bytes(*parent), messages, labels: labels.into(), copied_through })
}

/// Each uuid's 16 bytes, which are its `u128` big-endian. Lineage needs them sorted and deduplicated, as
/// `SessionUuids::new` leaves them, so a blob that is not is no row.
fn uuids_of(blob: &[u8]) -> Option<Box<[u128]>> {
    let (chunks, []) = blob.as_chunks::<16>() else { return None };
    let uuids: Box<[u128]> = chunks.iter().map(|c| u128::from_be_bytes(*c)).collect();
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
        has_generated_title,
        latest_prompt,
        mtime: _,
        last_event_at,
        awaiting_input,
        // Codex's alone, and only Claude's files are cached here.
        open_asks: _,
        total_tokens,
        model,
        effort,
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
        f.uuids.derived.as_ref().map_or(Value::Null, |d| Value::Blob(derived_blob(d))),
        text(model),
        text(effort),
        Value::Integer(i64::from(*has_generated_title)),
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
    let derived = match row.get_ref(19)?.as_blob_or_null()? {
        None => Some(None),
        Some(b) => derived_of(b).map(Some),
    };
    let (Some(id), Some(head), Some(uuids), Some(tools), Some(derived)) = (id, head, uuids, tools, derived) else {
        return Ok(None);
    };
    let mtime = from_ns(row.get(3)?);
    let forked_from: Option<String> = row.get(12)?;
    let summary = SessionSummary {
        id: id.to_string(),
        file_path: path.to_path_buf(),
        project_label: row.get(4)?,
        cwd: row.get(5)?,
        git_branch: row.get(6)?,
        title: row.get(7)?,
        has_generated_title: row.get::<_, i64>(22)? != 0,
        latest_prompt: row.get(8)?,
        mtime,
        last_event_at: row.get::<_, Option<i64>>(9)?.map(from_ns),
        awaiting_input: row.get::<_, i64>(10)? != 0,
        open_asks: Vec::new(),
        total_tokens: row.get::<_, i64>(11)? as u64,
        model: row.get(20)?,
        effort: row.get(21)?,
        forked_from: forked_from.clone(),
        copied_from: None,
        copied_overlap: None,
        forked_from_message: row.get(13)?,
        copied_from_message: None,
        fork_boundary: row.get(14)?,
        fork_label: row.get(15)?,
        provider: Provider::Claude,
    };
    let forked = SessionUuids::names_parent(forked_from.is_some(), derived.as_ref());
    let uuids = SessionUuids { id, head, uuids, forked, derived };
    let stamp = Stamp { len: row.get::<_, i64>(2)? as u64, mtime };
    Ok(Some(CachedFile { stamp, summary, uuids, tools }))
}
