//! What a session's subagents recorded about themselves: Claude Code's under `<session>/subagents/`,
//! Agy's as manifests under the session's `brain/` folder.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;

use serde::Deserialize;

use crate::store::Provider;

#[derive(Deserialize)]
struct Meta {
    #[serde(rename = "toolUseId")]
    tool_use_id: Option<String>,
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    effort: Option<String>,
    #[serde(rename = "perTurnEffort")]
    per_turn_effort: Option<String>,
}

/// The effort each subagent ran at, keyed by the id of the Agent call that launched it. An Agent call's input
/// rarely names an effort, so this is the only place the effort it got is recorded.
pub fn agent_efforts(session_file: &Path) -> HashMap<String, String> {
    if Provider::from_path(session_file) == Provider::Agy {
        return crate::store::agy::transcript::subagent_efforts(session_file);
    }
    let dir = session_file.with_extension("").join("subagents");
    let Ok(entries) = std::fs::read_dir(&dir) else { return HashMap::new() };
    let mut out = HashMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(stem) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".meta.json")) else {
            continue;
        };
        let Some(id) = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Meta>(&b).ok())
            .and_then(|m| m.tool_use_id)
        else {
            continue;
        };
        if let Some(effort) = first_effort(&dir.join(format!("{stem}.jsonl"))) {
            out.insert(id, effort);
        }
    }
    out
}

/// The first assistant line's effort: a subagent runs at one effort, and its transcript can be megabytes long.
fn first_effort(transcript: &Path) -> Option<String> {
    let file = std::fs::File::open(transcript).ok()?;
    BufReader::new(file).lines().map_while(Result::ok).find_map(|l| {
        let line: Line = serde_json::from_str(&l).ok()?;
        (line.kind.as_deref() == Some("assistant")).then(|| line.per_turn_effort.or(line.effort)).flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session_dir(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("cm-subagents-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("s1/subagents")).unwrap();
        root
    }

    #[test]
    fn maps_each_launching_call_to_its_subagents_effort() {
        let root = session_dir("map");
        let sub = root.join("s1/subagents");
        std::fs::write(sub.join("agent-a.meta.json"), r#"{"toolUseId":"toolu_A","model":"opus"}"#).unwrap();
        std::fs::write(
            sub.join("agent-a.jsonl"),
            "{\"type\":\"user\"}\nnot json\n{\"type\":\"assistant\",\"effort\":\"medium\"}\n{\"type\":\"assistant\",\"effort\":\"high\"}\n",
        )
        .unwrap();
        std::fs::write(sub.join("agent-b.meta.json"), r#"{"toolUseId":"toolu_B"}"#).unwrap();
        std::fs::write(sub.join("agent-b.jsonl"), "{\"type\":\"assistant\",\"effort\":\"high\",\"perTurnEffort\":\"max\"}\n").unwrap();
        // Not yet answered, no transcript, and an older meta without the call id: all left out.
        std::fs::write(sub.join("agent-c.meta.json"), r#"{"toolUseId":"toolu_C"}"#).unwrap();
        std::fs::write(sub.join("agent-c.jsonl"), "{\"type\":\"user\"}\n").unwrap();
        std::fs::write(sub.join("agent-d.meta.json"), r#"{"toolUseId":"toolu_D"}"#).unwrap();
        std::fs::write(sub.join("agent-e.meta.json"), r#"{"agentType":"Explore"}"#).unwrap();
        std::fs::write(sub.join("agent-e.jsonl"), "{\"type\":\"assistant\",\"effort\":\"low\"}\n").unwrap();

        let got = agent_efforts(&root.join("s1.jsonl"));
        let want: HashMap<String, String> =
            [("toolu_A", "medium"), ("toolu_B", "max")].map(|(k, v)| (k.into(), v.into())).into();
        assert_eq!(got, want);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_session_without_subagents_has_none() {
        let root = session_dir("none");
        assert!(agent_efforts(&root.join("other.jsonl")).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
}
