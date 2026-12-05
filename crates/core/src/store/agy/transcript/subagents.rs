use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::Path;

use serde::Deserialize;
use uuid::Uuid;

use super::super::{split_model_effort, tool_name, SessionFiles, StepKind, SPAWN_TOOL};
use super::{load, Pairing};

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

/// The effort each subagent ran at, keyed by the id of the `invoke_subagent` call that spawned it.
pub fn subagent_efforts(db_path: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(files) = SessionFiles::from_db(db_path) else { return out };
    let manifests = read_manifests(&files);
    if manifests.is_empty() {
        return out;
    }
    let Ok(loaded) = load(db_path) else { return out };
    let pairing = Pairing::of(&loaded);
    // A manifest that names the planner step takes one of that step's spawn calls: the one asking
    // for its role, else the first still free.
    let mut taken: HashMap<u64, HashSet<usize>> = HashMap::new();
    for m in &manifests {
        let Some(step) = m.spawn_step else { continue };
        let call = pairing.result_call.get(&step).cloned().or_else(|| {
            let line = loaded.lines.iter().find(|l| l.step_index == step && l.step_kind() == StepKind::Planner)?;
            let used = taken.entry(step).or_default();
            let free: Vec<usize> = (0..line.tool_calls.len())
                .filter(|k| tool_name(&line.tool_calls[*k].name) == SPAWN_TOOL && !used.contains(k))
                .collect();
            let asks_for = |k: usize, role: &str| {
                ["Role", "TypeName"].iter().any(|key| {
                    line.tool_calls[k].args.get(key).and_then(|v| v.as_str()).is_some_and(|v| v.eq_ignore_ascii_case(role))
                })
            };
            let by_role = m.role.as_deref().and_then(|role| free.iter().copied().find(|k| asks_for(*k, role)));
            let k = by_role.or(free.first().copied())?;
            used.insert(k);
            pairing.call_ids.get(&step)?.get(k).cloned()
        });
        let Some(call) = call else { continue };
        let Ok(sub) = Uuid::parse_str(&m.conversation) else { continue };
        if let Some(effort) = first_effort(&files.sibling(sub).transcript()) {
            out.insert(call, effort);
        }
    }
    out
}

/// The effort of a subagent's first response: it runs at one, and its export can be megabytes long.
fn first_effort(transcript: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct Head {
        #[serde(rename = "type", default)]
        kind: String,
        #[serde(default)]
        model: String,
    }
    let file = std::fs::File::open(transcript).ok()?;
    BufReader::new(file).lines().map_while(Result::ok).find_map(|l| {
        let head: Head = serde_json::from_str(&l).ok()?;
        (head.kind == "PLANNER_RESPONSE" && !head.model.is_empty())
            .then(|| split_model_effort(&head.model).1.map(str::to_string))
    })?
}

#[cfg(test)]
mod tests {
    use crate::store::agy::testkit::*;
    use super::*;
    use serde_json::json;

    #[test]
    fn subagent_efforts_key_on_the_spawning_call() {
        let root = temp_root("efforts");
        // Fixed ids, so the two manifests naming one planner step are read in a known order.
        let (by_result, reviewer, writer) = (Uuid::new_v4(), Uuid::from_u128(1), Uuid::from_u128(2));
        let mut s = Fixture::new(&root, Uuid::new_v4(), "/work/app");
        s.user("research")
            .planner("", &[("read_file", json!({})), ("invoke_subagent", json!({ "Role": "Scout" }))])
            .result("file")
            .result("spawned")
            .planner("", &[("invoke_subagent", json!({ "Role": "Writer" })), ("invoke_subagent", json!({ "Role": "Reviewer" }))])
            .result("spawned")
            .result("spawned");
        let files = s.write();
        std::fs::create_dir_all(files.subagents_dir()).unwrap();
        let manifest = |sub: Uuid, role: &str, step: u64| {
            std::fs::write(
                files.subagents_dir().join(format!("{sub}.json")),
                json!({ "conversationId": sub, "subagentDescriptor": { "role": role }, "spawnStepIndex": step }).to_string(),
            )
            .unwrap();
        };
        // One names its result step; two name the planner step that spawned both; one names no step at all.
        manifest(by_result, "Scout", 3);
        manifest(reviewer, "Reviewer", 4);
        manifest(writer, "Writer", 4);
        manifest(Uuid::new_v4(), "Ghost", 99);
        for (sub, model) in [(by_result, "gemini-4-neon-low"), (reviewer, "gemini-4-neon-max"), (writer, "gemini-4-neon")] {
            let mut f = Fixture::new(&root, sub, "/work/app");
            f.user("sub prompt").planner("sub answer", &[]).line(|l| l["model"] = json!(model));
            f.write();
        }

        let want: HashMap<String, String> =
            [("call_1_1", "low"), ("call_4_1", "max")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        assert_eq!(subagent_efforts(&files.db), want, "the reviewer takes the call asking for one; a model with no effort records none");
        assert!(subagent_efforts(&s.files().sibling(Uuid::new_v4()).db).is_empty());
        std::fs::remove_dir_all(&root).ok();
    }
}
