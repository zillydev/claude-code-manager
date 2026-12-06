//! A Codex session's children: every agent its threads spawned, each in its own rollout under the same root. One an
//! agent spawned sits under that agent (`<session>/<agent>/<child>`); its task name, the last segment of its
//! `agent_path`, is its handle.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::Child;
use crate::session::reader::DocKind;
use crate::store::codex::{self, spawn_calls, Index};

const AGENT_PATH: &str = "agent_path";

/// Fills `out` with every agent below the session `id` whose rollout is `path`.
pub(super) fn walk(path: &Path, id: &str, out: &mut Vec<Child>) {
    let Some(index) = codex::root_of(path).map(|root| codex::index(&root)) else { return };
    let agents = index.descendants(id);
    let mut calls: HashMap<String, HashMap<String, String>> = HashMap::new();
    for r in agents {
        let Some(spawner) = r.parent.clone() else { continue };
        let by_child = calls.entry(spawner.clone()).or_insert_with(|| spawner_path(&index, &spawner, path).map(|p| spawn_calls(&p)).unwrap_or_default());
        let mut c = Child::new(r.id.clone(), DocKind::Subagent, r.path.clone());
        c.tool_use_id = by_child.get(&r.id).cloned();
        c.parent_agent = (spawner != id).then_some(spawner);
        if let Some(meta) = first_meta(&r.path) {
            let s = |k: &str| meta.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
            let spawn = meta.pointer("/source/subagent/thread_spawn");
            let agent_path = s(AGENT_PATH).or_else(|| spawn.and_then(|t| t.get(AGENT_PATH)?.as_str().map(str::to_string)));
            c.name = agent_path.as_deref().and_then(|p| p.rsplit('/').next()).filter(|n| !n.is_empty()).map(str::to_string);
            c.role = s("agent_role").or_else(|| spawn.and_then(|t| t.get("agent_role")?.as_str().map(str::to_string)));
            let pairs = [
                ("name", c.name.clone().map(Value::from)),
                (AGENT_PATH, agent_path.map(Value::from)),
                ("nickname", s("agent_nickname").map(Value::from)),
                ("role", c.role.clone().map(Value::from)),
                ("spawnDepth", spawn.and_then(|t| t.get("depth")).cloned()),
            ];
            c.meta = pairs.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?))).collect();
        }
        out.push(c);
    }
}

/// The session `id`'s handle: the shortest prefix of its id, from 8 characters, that no other session under its root
/// starts with, as `resolve_session` names it.
pub(super) fn session_short(path: &Path, id: &str) -> String {
    let index = codex::root_of(path).map(|root| codex::index(&root)).unwrap_or_default();
    crate::store::paths::short_id(id, index.sessions().map(|r| r.id.as_str()))
}

/// The rollouts of every agent below the session at `path`.
pub(super) fn sources(path: &Path, id: &str, out: &mut Vec<PathBuf>) {
    let Some(index) = codex::root_of(path).map(|root| codex::index(&root)) else { return };
    out.extend(index.descendants(id).into_iter().map(|r| r.path.clone()));
}

fn spawner_path(index: &Index, spawner: &str, session: &Path) -> Option<PathBuf> {
    index.get(spawner).map(|r| r.path.clone()).or_else(|| (codex::rollout_id(session)?.to_string() == spawner).then(|| session.to_path_buf()))
}

/// A rollout's first `session_meta` payload: an agent's own.
fn first_meta(path: &Path) -> Option<Value> {
    use std::io::BufRead;
    let mut line = String::new();
    std::io::BufReader::new(std::fs::File::open(path).ok()?).read_line(&mut line).ok()?;
    let v: Value = serde_json::from_str(&line).ok()?;
    (v.get("type")?.as_str()? == "session_meta").then(|| v.get("payload").cloned()).flatten()
}
