//! An Antigravity session's children: the conversations its `subagents/` manifests name, and its swarm's workers and
//! board from `swarm/`. A worker's manifest and its roster entry are one child.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::{pick, Child};
use crate::session::reader::{board, DocKind};
use crate::store::agy::swarm::Swarm;
use crate::store::agy::transcript::{read_manifests, Manifest};
use crate::store::agy::SessionFiles;
use crate::store::paths;

const MEMBER_META: &[&str] = &["role", "model", "workspace_mode", "phase", "last_read_seq", "killed", "wake_mode"];
const WORKER_PREFIX: &str = "Swarm Worker (";

/// Fills `out` with the session's children, and returns the session that owns the swarm it inherited, if any.
pub(super) fn walk(db: &Path, id: &str, out: &mut Vec<Child>) -> Option<String> {
    let files = SessionFiles::from_db(db)?;
    let conversation = |cid: &str| paths::agy_conversations_dir(&files.root).join(format!("{cid}.db"));
    let swarm = Swarm::read(&files);
    let inherited = swarm.as_ref().is_some_and(|s| s.inherited(id));
    if let Some(s) = &swarm {
        for m in s.members.iter().filter(|m| m.role == "worker" && !m.conversation_id.is_empty()) {
            let mut c = Child::new(m.conversation_id.clone(), DocKind::SwarmWorker, conversation(&m.conversation_id));
            c.name = Some(m.name.clone());
            c.role = Some(m.role.clone());
            c.inherited = inherited;
            c.meta.insert("swarm_id".to_string(), json!(s.swarm_id));
            c.meta.insert("name".to_string(), json!(m.name));
            c.meta.extend(pick(&m.fields, MEMBER_META));
            out.push(c);
        }
    }
    for m in read_manifests(&files) {
        let worker = m.type_name.as_deref() == Some("worker");
        if let Some(c) = out.iter_mut().find(|c| c.id.eq_ignore_ascii_case(&m.conversation)) {
            c.meta.extend(manifest_meta(&m, worker));
            continue;
        }
        let kind = if worker { DocKind::SwarmWorker } else { DocKind::Subagent };
        let mut c = Child::new(m.conversation.clone(), kind, conversation(&m.conversation));
        c.meta = manifest_meta(&m, worker);
        if worker {
            // A worker the roster no longer lists is still named in its manifest's role.
            c.name = m.role.as_deref().and_then(|r| r.strip_prefix(WORKER_PREFIX)?.strip_suffix(')')).map(str::to_string);
            c.role = Some("worker".to_string());
        } else {
            c.role = m.role;
        }
        out.push(c);
    }
    let s = swarm?;
    let mut board = Child::new("board".to_string(), DocKind::SwarmBoard, s.board());
    board.short = "board".to_string();
    board.name = s.title.clone();
    board.inherited = inherited;
    board.meta = board::meta(&s, id);
    out.push(board);
    inherited.then_some(s.swarm_id)
}

/// The session's manifests, the conversations they name (database and WAL) and its swarm's files.
pub(super) fn sources(db: &Path, out: &mut Vec<PathBuf>) {
    let Some(files) = SessionFiles::from_db(db) else { return };
    let conversations = paths::agy_conversations_dir(&files.root);
    for manifest in std::fs::read_dir(files.subagents_dir()).into_iter().flatten().flatten().map(|e| e.path()) {
        // A manifest is named for the conversation it spawned, so its files are known without reading it.
        let child = manifest.file_stem().and_then(|s| s.to_str()).and_then(|cid| SessionFiles::from_db(&conversations.join(format!("{cid}.db"))));
        if let Some(child) = child {
            out.push(child.wal());
            out.push(child.db);
        }
        out.push(manifest);
    }
    let swarm = Swarm::dir(&files);
    out.extend(["swarm.json", "members.json", "plan.json", "board.jsonl"].map(|f| swarm.join(f)));
}

/// A manifest's fields; a worker's role is its roster's, so its manifest role (`Swarm Worker (<name>)`) is left out.
fn manifest_meta(m: &Manifest, worker: bool) -> Map<String, Value> {
    let pairs = [
        ("role", m.role.as_ref().filter(|_| !worker).map(|r| json!(r))),
        ("typeName", m.type_name.as_ref().map(|t| json!(t))),
        ("state", m.state.as_ref().map(|s| json!(s))),
        ("spawnStepIndex", m.spawn_step.map(|s| json!(s))),
    ];
    pairs.into_iter().filter_map(|(k, v)| Some((k.to_string(), v?))).collect()
}
