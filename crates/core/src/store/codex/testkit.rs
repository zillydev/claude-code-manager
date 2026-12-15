//! Codex roots for tests: copies of the sanitized fixtures under `testdata/codex/`, with sessions and spawned agents
//! added beside them as Codex writes them.

// Fixture builders run only in tests (here and through other crates' `testkit` feature): a bad fixture panics.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::index;

/// The fixture root `name` in the source tree, read in place.
pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/codex").join(name)
}

/// A temporary Codex root, removed when dropped.
pub struct Root {
    pub dir: PathBuf,
}

impl Root {
    /// Every rollout and thread name of the fixtures, in one root.
    pub fn of(fixtures: &[&str]) -> Root {
        let dir = std::env::temp_dir().join(format!("ccm-codex-{}", uuid::Uuid::new_v4()));
        let mut names = String::new();
        for name in fixtures {
            copy_tree(&fixture(name).join("sessions"), &dir.join("sessions"));
            names.push_str(&std::fs::read_to_string(fixture(name).join("session_index.jsonl")).unwrap_or_default());
        }
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("session_index.jsonl"), names).unwrap();
        Root { dir }
    }

    /// The rollout whose id starts with `prefix`.
    pub fn rollout(&self, prefix: &str) -> PathBuf {
        let found = index(&self.dir).rollouts.into_iter().find(|r| r.id.starts_with(prefix));
        found.unwrap_or_else(|| panic!("no rollout {prefix} under {}", self.dir.display())).path
    }

    pub fn remove(&self, prefix: &str) {
        std::fs::remove_file(self.rollout(prefix)).unwrap();
    }

    /// A copy of the rollout `prefix` as the thread `id`: every mention of its id rewritten.
    pub fn copy_as(&self, prefix: &str, id: &str) -> PathBuf {
        let from = self.rollout(prefix);
        let old = super::rollout_id(&from).unwrap().to_string();
        let to = from.with_file_name(from.file_name().unwrap().to_str().unwrap().replace(&old, id));
        std::fs::write(&to, std::fs::read_to_string(&from).unwrap().replace(&old, id)).unwrap();
        to
    }

    /// An agent `id` at `agent_path`, spawned in the last turn of the rollout `spawner`: the spawner gains the
    /// `spawn_agent` call, its `SubAgentActivity` and the call's output before that turn completes, and the agent a
    /// rollout of one task, answered.
    pub fn spawn(&self, spawner: &str, id: &str, agent_path: &str) -> PathBuf {
        let path = self.rollout(spawner);
        let parent = super::rollout_id(&path).unwrap().to_string();
        let mut lines: Vec<String> = std::fs::read_to_string(&path).unwrap().lines().map(str::to_string).collect();
        let parsed: Vec<Value> = lines.iter().map(|l| serde_json::from_str(l).unwrap()).collect();
        let done = parsed.iter().rposition(|v| v["payload"]["type"] == "task_complete").unwrap();
        let (at, ordinal, turn) = (&parsed[done]["timestamp"], parsed[done]["ordinal"].as_u64().unwrap(), &parsed[done]["payload"]["turn_id"]);
        let call = format!("call_{}", &id[..8]);
        let task = agent_path.rsplit('/').next().unwrap();
        let line = |kind: &str, payload: Value| codex_line(at, ordinal, kind, payload);
        let added = [
            line("response_item", json!({ "type": "function_call", "name": "spawn_agent", "namespace": "collaboration", "call_id": call, "arguments": json!({ "task_name": task, "message": "gAAAA" }).to_string() })),
            line("event_msg", json!({ "type": "item_completed", "turn_id": turn, "item": { "type": "SubAgentActivity", "id": call, "kind": "started", "agent_thread_id": id, "agent_path": agent_path } })),
            line("response_item", json!({ "type": "function_call_output", "call_id": call, "output": json!({ "task_name": agent_path }).to_string() })),
        ];
        lines.splice(done..done, added);
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();

        let own = format!("{}-0000-7000-8000-000000000001", &id[..8]);
        let meta = json!({
            "id": id, "session_id": parent, "parent_thread_id": parent, "thread_source": "subagent", "agent_path": agent_path,
            "cwd": "/work", "cli_version": "0.174.0", "subagent_history_start_ordinal": 0,
            "source": { "subagent": { "thread_spawn": { "parent_thread_id": parent, "depth": agent_path.matches('/').count() - 1, "agent_path": agent_path } } },
        });
        let author = agent_path.rsplit_once('/').unwrap().0;
        let task_text = [json!({ "type": "input_text", "text": "Message Type: NEW_TASK\nPayload:\n" }), json!({ "type": "encrypted_content", "encrypted_content": "gAAAA" })];
        let agent = [
            codex_line(at, 0, "session_meta", meta),
            codex_line(at, 1, "event_msg", json!({ "type": "task_started", "turn_id": own })),
            codex_line(at, 2, "turn_context", json!({ "turn_id": own, "model": "gpt-6.2-sol", "effort": "low" })),
            codex_line(at, 3, "response_item", json!({ "type": "agent_message", "id": format!("amsg_{own}"), "author": author, "recipient": agent_path, "content": task_text })),
            codex_line(at, 4, "event_msg", json!({ "type": "item_completed", "turn_id": own, "item": { "type": "AgentMessage", "id": "msg_1", "content": [{ "type": "Text", "text": "done" }] } })),
            codex_line(at, 5, "event_msg", json!({ "type": "task_complete", "turn_id": own, "duration_ms": 1000 })),
        ];
        let file = path.with_file_name(format!("rollout-2026-12-07T03-35-00-{id}.jsonl"));
        std::fs::write(&file, agent.join("\n") + "\n").unwrap();
        file
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).ok();
    }
}

/// A line laid out as Codex writes it: time, ordinal and type ahead of the payload.
pub fn codex_line(at: &Value, ordinal: u64, kind: &str, payload: Value) -> String {
    format!(r#"{{"timestamp":{at},"ordinal":{ordinal},"type":"{kind}","payload":{payload}}}"#)
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let dest = to.join(e.file_name());
        if e.path().is_dir() {
            copy_tree(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}
