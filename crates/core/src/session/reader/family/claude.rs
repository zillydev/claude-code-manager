//! A Claude Code session's children, under `<session>/`: `subagents/agent-<id>.{jsonl,meta.json}` (subagents and
//! teammates), `workflows/wf_<id>.json` (workflow runs) and `subagents/workflows/wf_<id>/agent-<id>.*` (their agents).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::{pick, read_json, str_of, Child, FORKED_SKILL};
use crate::session::reader::{workflow, DocKind};

const SUBAGENT_META: &[&str] = &["agentType", "description", "name", "parentAgentId", "spawnDepth", "worktreePath", "model", "isFork"];
const TEAMMATE_META: &[&str] = &["name", "teamName", "color", "spawnedAgentType", "model"];
const RUN_META: &[&str] = &[
    "workflowName",
    "status",
    "summary",
    "durationMs",
    "defaultModel",
    "agentCount",
    "totalTokens",
    "totalToolCalls",
    "scriptPath",
    "phases",
    "startTime",
];
const PROGRESS_META: &[&str] = &["label", "phaseIndex", "phaseTitle", "index", "model", "state", "attempt", "tokens", "toolCalls", "durationMs"];

pub(super) fn walk(session: &Path, out: &mut Vec<Child>) {
    let dir = session.with_extension("");
    let subagents = dir.join("subagents");
    for (id, files) in agents(&subagents) {
        out.push(agent(id, &files));
    }
    let runs = runs(&dir.join("workflows"));
    let mut seen: HashSet<String> = HashSet::new();
    for (path, run) in &runs {
        let id = str_of(run, "runId").unwrap_or_else(|| stem(path));
        seen.insert(id.clone());
        out.push(workflow(&id, path, run));
        workflow_agents(&id, run, &subagents.join("workflows").join(&id), out);
    }
    // A run still going has its agents' files before its record, and a stopped one may never get one.
    let Ok(entries) = std::fs::read_dir(subagents.join("workflows")) else { return };
    let mut rest: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir() && !seen.contains(&stem(p))).collect();
    rest.sort();
    for dir in rest {
        let run = workflow::record_of(&dir);
        out.push(workflow(&stem(&dir), &dir, &run));
        workflow_agents(&stem(&dir), &run, &dir, out);
    }
}

/// Every file under `<session>/subagents/`, and the run records in `<session>/workflows/`.
pub(super) fn sources(session: &Path, out: &mut Vec<PathBuf>) {
    let dir = session.with_extension("");
    files_under(&dir.join("subagents"), out);
    out.extend(runs_in(&dir.join("workflows")));
}

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match entry.file_type() {
            Ok(t) if t.is_dir() => files_under(&entry.path(), out),
            Ok(_) => out.push(entry.path()),
            Err(_) => {}
        }
    }
}

/// One agent's files: `meta` is its `.meta.json`, `transcript` its `.jsonl`, `skill` the `.forked-skill.json` of an
/// agent a skill was forked into; any may be missing.
#[derive(Default)]
struct AgentFiles {
    meta: Option<PathBuf>,
    transcript: Option<PathBuf>,
    skill: Option<PathBuf>,
}

impl AgentFiles {
    fn meta(&self) -> Map<String, Value> {
        self.meta.as_deref().and_then(read_json).unwrap_or_default()
    }
}

/// The agents in `dir`, by agentId.
fn agents(dir: &Path) -> BTreeMap<String, AgentFiles> {
    let mut out: BTreeMap<String, AgentFiles> = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return out };
    for path in entries.flatten().map(|e| e.path()) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix("agent-")) else { continue };
        if let Some(id) = name.strip_suffix(".forked-skill.json").map(str::to_string) {
            out.entry(id).or_default().skill = Some(path);
        } else if let Some(id) = name.strip_suffix(".meta.json").map(str::to_string) {
            out.entry(id).or_default().meta = Some(path);
        } else if let Some(id) = name.strip_suffix(".jsonl").map(str::to_string) {
            out.entry(id).or_default().transcript = Some(path);
        }
    }
    out.retain(|id, _| !id.is_empty());
    out
}

fn transcript_of(dir: &Path, id: &str, files: &AgentFiles) -> PathBuf {
    files.transcript.clone().unwrap_or_else(|| dir.join(format!("agent-{id}.jsonl")))
}

fn agent(id: String, files: &AgentFiles) -> Child {
    let meta = files.meta();
    let teammate = meta.get("taskKind").and_then(Value::as_str) == Some("in_process_teammate");
    let dir = files.transcript.as_ref().or(files.meta.as_ref()).and_then(|p| p.parent()).unwrap_or(Path::new(""));
    let path = transcript_of(dir, &id, files);
    let mut c = Child::new(id, if teammate { DocKind::Teammate } else { DocKind::Subagent }, path);
    c.name = str_of(&meta, "name");
    c.description = str_of(&meta, "description");
    // A teammate's agentType is its own name; what it runs as is spawnedAgentType.
    c.role = str_of(&meta, if teammate { "spawnedAgentType" } else { "agentType" });
    c.parent_agent = str_of(&meta, "parentAgentId");
    c.tool_use_id = str_of(&meta, "toolUseId");
    c.meta = pick(&meta, if teammate { TEAMMATE_META } else { SUBAGENT_META });
    if let Some(skill) = &files.skill {
        let name = read_json(skill).and_then(|s| str_of(&s, "skillName"));
        c.meta.insert(FORKED_SKILL.to_string(), json!(name.unwrap_or_default()));
    }
    c
}

/// The run records' files in `dir`.
fn runs_in(dir: &Path) -> impl Iterator<Item = PathBuf> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json") && stem(p).starts_with("wf_"))
}

/// The run records in `dir`, oldest first.
fn runs(dir: &Path) -> Vec<(PathBuf, Map<String, Value>)> {
    let mut out: Vec<(PathBuf, Map<String, Value>)> = runs_in(dir)
        .map(|p| {
            let run = read_json(&p).unwrap_or_default();
            (p, run)
        })
        .collect();
    out.sort_by_key(|(p, run)| (run.get("startTime").and_then(Value::as_u64), stem(p)));
    out
}

fn workflow(id: &str, path: &Path, run: &Map<String, Value>) -> Child {
    let mut c = Child::new(id.to_string(), DocKind::Workflow, path.to_path_buf());
    c.name = str_of(run, "workflowName");
    c.description = str_of(run, "summary");
    c.meta = pick(run, RUN_META);
    c
}

/// A run's agents: each `workflow_agent` item of its record's `workflowProgress` and each agent file in `dir`, with the
/// `p.k` of its call in the run's document.
fn workflow_agents(run_id: &str, run: &Map<String, Value>, dir: &Path, out: &mut Vec<Child>) {
    let files = agents(dir);
    let ids: Vec<String> = files.keys().cloned().collect();
    for (p, slots) in workflow::layout(run, &ids).into_iter().enumerate() {
        for (k, slot) in slots.into_iter().enumerate() {
            // A queued agent that never started is a call in the run's document, with no files to be a child by.
            let Some(id) = slot.id else { continue };
            let mut c = workflow_agent(run_id, id.clone(), dir, files.get(&id).unwrap_or(&AgentFiles::default()));
            if let Some(item) = slot.item {
                c.description = str_of(item, "label").or(c.description);
                c.meta.extend(pick(item, PROGRESS_META));
            }
            c.meta.insert("call".to_string(), json!(format!("{}.{}", p + 1, k + 1)));
            out.push(c);
        }
    }
}

/// The agentIds of the `agent-<id>` files in `dir`.
pub(in crate::session::reader) fn agent_ids(dir: &Path) -> Vec<String> {
    agents(dir).into_keys().collect()
}

fn workflow_agent(run_id: &str, id: String, dir: &Path, files: &AgentFiles) -> Child {
    let meta = files.meta();
    let mut c = Child::new(id.clone(), DocKind::WorkflowAgent, transcript_of(dir, &id, files));
    c.description = str_of(&meta, "description");
    c.role = str_of(&meta, "agentType");
    c.workflow = Some(run_id.to_string());
    c.meta.insert("workflow".to_string(), json!(run_id));
    if let Some(phase) = str_of(&meta, "workflowPhase") {
        c.meta.insert("phaseTitle".to_string(), json!(phase));
    }
    c
}

fn stem(p: &Path) -> String {
    p.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string()
}
