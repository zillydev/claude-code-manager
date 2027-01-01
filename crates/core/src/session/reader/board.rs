//! An Antigravity swarm's board as a document: turn `#n` is the `board.jsonl` line with `seq` n, a `brief` when the
//! coordinator assigned work with it and a `post` otherwise, addressed also by its `request_id`.

use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use serde_json::{json, Map, Value};

use super::family::pick;
use super::{assign_ids, Doc, DocKind, Kind, Origin, Part, Turn};
use crate::store::agy::swarm::{read_board, Swarm};
use crate::store::Provider;

const MEMBER: &[&str] = &["conversation_id", "role", "model", "workspace_mode", "phase", "last_read_seq", "killed"];

/// The board whose `board.jsonl` is `board`, read with the rest of its swarm dir.
pub fn open(board: &Path) -> Result<Doc> {
    let files = Swarm::files_of(board).with_context(|| format!("{} is not in a swarm dir under brain/", board.display()))?;
    let swarm = Swarm::read(&files).with_context(|| format!("{} has no swarm.json or members.json", Swarm::dir(&files).display()))?;
    let mut posts = read_board(board);
    posts.sort_by_key(|p| p.seq);
    let numbered = posts.iter().enumerate().all(|(i, p)| p.seq == i as u64 + 1);
    let mut turns: Vec<Turn> = posts
        .into_iter()
        .enumerate()
        .map(|(i, p)| Turn {
            n: i + 1,
            id: String::new(),
            uuids: p.request_id.map(|r| r.to_ascii_lowercase()).into_iter().filter(|r| !r.is_empty()).collect(),
            segment: 1,
            kind: if p.brief { Kind::Brief } else { Kind::Post },
            ts: p.time.as_deref().and_then(local_time),
            parts: vec![Part::Text(format!("{}: {}", p.agent, p.text))],
            fork: None,
            reply: None,
        })
        .collect();
    assign_ids(&mut turns);
    let mut meta = meta(&swarm, &files.id.to_string());
    if !numbered {
        meta.insert("warning".to_string(), json!("seq is not 1..N: turn #n is the nth line in seq order"));
    }
    let goal = swarm.plan.pointer("/goal/title").and_then(Value::as_str).map(str::to_string);
    Ok(Doc {
        session_id: "board".to_string(),
        provider: Provider::Agy,
        title: swarm.title.clone().or(goal).unwrap_or_else(|| "(untitled)".to_string()),
        path: board.to_path_buf(),
        cwd: None,
        git_branch: None,
        models: Vec::new(),
        efforts: Vec::new(),
        file_bytes: std::fs::metadata(board).map_or(0, |m| m.len()),
        segments: 1,
        abandoned: 0,
        turns,
        origin: Origin { kind: DocKind::SwarmBoard, meta, ..Origin::default() },
        forked_from: None,
    })
}

/// The swarm's metadata as `cid`'s `brain/` holds it: `inherited_from` names the session running it when a fork
/// copied it.
pub(super) fn meta(s: &Swarm, cid: &str) -> Map<String, Value> {
    let members: Vec<Value> = s
        .members
        .iter()
        .map(|m| {
            let mut entry = Map::from_iter([("name".to_string(), json!(m.name))]);
            entry.extend(pick(&m.fields, MEMBER));
            Value::Object(entry)
        })
        .collect();
    let mut meta = Map::new();
    meta.insert("swarm_id".to_string(), json!(s.swarm_id));
    meta.insert("created_at".to_string(), json!(s.created_at));
    meta.insert("backend".to_string(), json!(s.backend));
    meta.insert("title".to_string(), json!(s.title));
    for k in ["goal", "threads", "tasks"] {
        if let Some(v) = s.plan.get(k) {
            meta.insert(k.to_string(), v.clone());
        }
    }
    meta.insert("members".to_string(), Value::Array(members));
    meta.insert("posts".to_string(), json!(s.posts));
    if s.inherited(cid) {
        meta.insert("inherited_from".to_string(), json!(s.swarm_id));
    }
    meta
}

/// A board `time`: local `YYYY-MM-DD HH:MM:SS`, or an RFC 3339 instant.
pub fn local_time(s: &str) -> Option<DateTime<Utc>> {
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Some(t.with_timezone(&Utc));
    }
    let naive = NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M:%S").ok()?;
    Local.from_local_datetime(&naive).earliest().map(|t| t.with_timezone(&Utc))
}

#[cfg(test)]
mod tests;
