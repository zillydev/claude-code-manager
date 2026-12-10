//! What a rollout's first line, `session_meta`, says of its thread: where it ran, which CLI wrote it, the session a
//! fork came from and where its history in that session ends, and a spawned agent's place under its spawner.

use std::io::{BufRead, BufReader};
use std::path::Path;

use serde_json::Value;

/// What a rollout's `session_meta` says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Meta {
    pub id: String,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub version: Option<String>,
    /// The session a fork was made from. A spawned agent's fork link is its spawner, which [`AgentMeta`] names.
    pub forked_from: Option<String>,
    /// Where a fork's history in its parent ends: the parent's turns are read from the parent's rollout, not copied.
    pub history_base: Option<HistoryBase>,
    pub agent: Option<AgentMeta>,
}

/// A fork's `session_meta.history_base`: its parent's lines below `end_ordinal` are the fork's history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryBase {
    pub thread: String,
    pub end_ordinal: u64,
}

/// What a spawned agent's `session_meta` says of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentMeta {
    pub parent: String,
    /// `/root/child`: its task name is the last segment.
    pub path: String,
    pub nickname: Option<String>,
    pub role: Option<String>,
    pub depth: Option<u64>,
    /// Lines below this ordinal are its spawner's history, copied in.
    pub history_start: u64,
}

impl AgentMeta {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// What the rollout at `path` says of its thread in its first line, read alone; `None` before Codex wrote it.
pub fn head_meta(path: &Path) -> Option<Meta> {
    let mut first = Vec::new();
    BufReader::new(std::fs::File::open(path).ok()?).read_until(b'\n', &mut first).ok()?;
    let line: Value = serde_json::from_slice(&first).ok()?;
    let payload = line.get("payload").unwrap_or(&Value::Null);
    (line.get("type").and_then(Value::as_str) == Some("session_meta")).then(|| meta_of(payload))
}

pub(super) fn meta_of(p: &Value) -> Meta {
    let s = |v: Option<&Value>| v.and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let agent = (p.get("thread_source").and_then(Value::as_str) == Some("subagent")).then(|| {
        let spawn = p.pointer("/source/subagent/thread_spawn");
        AgentMeta {
            parent: s(p.get("parent_thread_id")).or_else(|| s(spawn.and_then(|t| t.get("parent_thread_id")))).unwrap_or_default(),
            path: s(p.get("agent_path")).or_else(|| s(spawn.and_then(|t| t.get("agent_path")))).unwrap_or_default(),
            nickname: s(p.get("agent_nickname")),
            role: s(p.get("agent_role")).or_else(|| s(spawn.and_then(|t| t.get("agent_role")))),
            depth: spawn.and_then(|t| t.get("depth")).and_then(Value::as_u64),
            history_start: p.get("subagent_history_start_ordinal").and_then(Value::as_u64).unwrap_or(0),
        }
    });
    Meta {
        id: s(p.get("id")).unwrap_or_default(),
        cwd: s(p.get("cwd")),
        branch: s(p.pointer("/git/branch")),
        version: s(p.get("cli_version")),
        forked_from: s(p.get("forked_from_id")).filter(|_| agent.is_none()),
        history_base: p.get("history_base").filter(|_| agent.is_none()).and_then(|h| {
            Some(HistoryBase { thread: s(h.get("thread_id"))?, end_ordinal: h.get("end_ordinal_exclusive")?.as_u64()? })
        }),
        agent,
    }
}
