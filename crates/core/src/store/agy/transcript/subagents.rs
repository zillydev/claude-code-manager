use serde::Deserialize;

use super::super::SessionFiles;

/// A subagent this session spawned, from `brain/<cid>/.system_generated/subagents/<uuid>.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Manifest {
    pub(crate) conversation: String,
    pub(crate) role: Option<String>,
    /// `worker` for a swarm worker, `self` for an `invoke_subagent` child.
    pub(crate) type_name: Option<String>,
    /// `SUBAGENT_STATE_ALIVE`, `SUBAGENT_STATE_KILLED`, …
    pub(crate) state: Option<String>,
    pub(crate) spawn_step: Option<u64>,
}

#[derive(Deserialize)]
struct ManifestFile {
    #[serde(rename = "conversationId", default)]
    conversation_id: String,
    #[serde(rename = "subagentDescriptor", default)]
    descriptor: serde_json::Value,
    #[serde(rename = "spawnStepIndex", default)]
    spawn_step_index: Option<u64>,
    #[serde(default)]
    state: Option<String>,
}

pub(crate) fn read_manifests(files: &SessionFiles) -> Vec<Manifest> {
    let Ok(entries) = std::fs::read_dir(files.subagents_dir()) else { return Vec::new() };
    let mut out: Vec<Manifest> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| {
            let file: ManifestFile = serde_json::from_slice(&std::fs::read(&p).ok()?).ok()?;
            let conversation = if file.conversation_id.is_empty() {
                p.file_stem()?.to_str()?.to_string()
            } else {
                file.conversation_id
            };
            let role = match &file.descriptor {
                serde_json::Value::String(s) => Some(s.clone()),
                d => ["role", "Role", "name", "typeName", "TypeName"]
                    .iter()
                    .find_map(|k| d.get(k).and_then(|v| v.as_str()).map(str::to_string)),
            };
            let type_name = ["typeName", "TypeName"].iter().find_map(|k| file.descriptor.get(k)?.as_str().map(str::to_string));
            Some(Manifest {
                conversation,
                role: role.filter(|r| !r.trim().is_empty()),
                type_name,
                state: file.state,
                spawn_step: file.spawn_step_index,
            })
        })
        .collect();
    out.sort_by(|a, b| (a.spawn_step, &a.conversation).cmp(&(b.spawn_step, &b.conversation)));
    out
}
