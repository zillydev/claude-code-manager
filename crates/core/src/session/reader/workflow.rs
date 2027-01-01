//! A Claude Code workflow run as a document, from its run record `<session>/workflows/wf_<id>.json`, its journal
//! `<session>/subagents/workflows/wf_<id>/journal.jsonl` and its agents' `agent-<agentId>.jsonl` files. Turn `#p` is
//! phase p; call `p.k` is that phase's kth agent, with the agent's whole prompt and whole result.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};

use super::family::{agent_ids, pick, read_json, str_of};
use super::tool::WORKFLOW_AGENT;
use super::{Call, CallResult, Doc, DocKind, Kind, Origin, Part, Section, Turn};
use crate::store::Provider;

type Obj = Map<String, Value>;

const META: &[&str] =
    &["workflowName", "status", "durationMs", "defaultModel", "agentCount", "totalTokens", "totalToolCalls", "scriptPath", "runId", "taskId", "summary"];
const INPUT: &[&str] = &["label", "agentId", "model", "state", "attempt", "tokens", "toolCalls", "durationMs"];
const FAILED: &[&str] = &["failed", "error", "killed"];
pub(super) const NO_PHASE: &str = "(no phase)";
/// The line a prompt or result read from the run record's ~400-character preview opens with.
const PROMPT_PREVIEW: &str = "(preview: the run record's first 400 chars at most; transcript missing)";
const RESULT_PREVIEW: &str = "(preview: the run record's first 400 chars at most; journal has no result)";
/// Whether a workflow agent's prompt or result is the run record's preview, read where the whole is missing.
pub(super) fn is_preview(text: &str) -> bool {
    text.starts_with(PROMPT_PREVIEW) || text.starts_with(RESULT_PREVIEW)
}

/// The run's texts that are not turns, as `show <wf> <section>` names them.
pub const SECTIONS: [&str; 5] = ["script", "args", "logs", "result", "error"];

/// One agent of a run: its `workflowProgress` item, or only its file when the record does not list it. An item queued
/// but never started has no agentId.
pub(super) struct Slot<'a> {
    pub id: Option<String>,
    pub item: Option<&'a Obj>,
}

/// The run's agents by turn: one list per `phases` entry, each in `index` order, then a `(no phase)` list (when not
/// empty) of the agents naming no listed phase and the agent files in `extra` the record does not list.
pub(super) fn layout<'a>(run: &'a Obj, extra: &[String]) -> Vec<Vec<Slot<'a>>> {
    let phases = run.get("phases").and_then(Value::as_array).map_or(0, Vec::len);
    let num = |o: &Obj, k: &str| o.get(k).and_then(Value::as_u64).unwrap_or(0);
    let mut items: Vec<&Obj> = run
        .get("workflowProgress")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .filter(|o| o.get("type").and_then(Value::as_str) == Some("workflow_agent"))
        .collect();
    items.sort_by_key(|o| num(o, "index"));
    let mut turns: Vec<Vec<Slot>> = (0..=phases).map(|_| Vec::new()).collect();
    let mut listed: HashSet<String> = HashSet::new();
    for item in items {
        let id = str_of(item, "agentId");
        let p = num(item, "phaseIndex") as usize;
        listed.extend(id.clone());
        turns[if (1..=phases).contains(&p) { p - 1 } else { phases }].push(Slot { id, item: Some(item) });
    }
    turns[phases].extend(extra.iter().filter(|id| !listed.contains(*id)).map(|id| Slot { id: Some(id.clone()), item: None }));
    if turns[phases].is_empty() {
        turns.pop();
    }
    turns
}

/// The run whose record is `record`; given the run's agents' dir instead, the run as [`record_of`] that dir.
pub fn open(record: &Path) -> Result<Doc> {
    let stem = record.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    let (run, dir) = if record.is_dir() {
        (record_of(record), record.to_path_buf())
    } else {
        let run = read_json(record).with_context(|| format!("{} is not a workflow run record", record.display()))?;
        let session_dir = record.parent().and_then(Path::parent).unwrap_or(Path::new(""));
        let dir = session_dir.join("subagents").join("workflows").join(str_of(&run, "runId").unwrap_or_else(|| stem.to_string()));
        (run, dir)
    };
    let run_id = str_of(&run, "runId").unwrap_or_else(|| stem.to_string());
    let journal = Journal::read(&dir.join("journal.jsonl"));
    let phases: Vec<&Obj> = run.get("phases").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).collect();
    let mut models: Vec<String> = Vec::new();
    let mut turns: Vec<Turn> = Vec::new();
    let mut phase_meta: Vec<Value> = Vec::new();
    for (p, slots) in layout(&run, &agent_ids(&dir)).into_iter().enumerate() {
        let phase = phases.get(p);
        let title = phase.and_then(|o| str_of(o, "title")).unwrap_or_else(|| NO_PHASE.to_string());
        let detail = phase.and_then(|o| str_of(o, "detail"));
        let agents = format!("{} agent{}", slots.len(), if slots.len() == 1 { "" } else { "s" });
        let heading = match &detail {
            Some(d) => format!("{title} — {d} · {agents}"),
            None => format!("{title} · {agents}"),
        };
        phase_meta.push(json!({ "title": title, "detail": detail, "agents": slots.len() }));
        let started = slots.iter().filter_map(|s| s.item?.get("startedAt")?.as_i64()).min();
        let mut parts = vec![Part::Text(heading)];
        for (k, slot) in slots.iter().enumerate() {
            let call = agent_call(k + 1, slot, &dir, &journal);
            if let Some(m) = call.input.get("model").and_then(Value::as_str).filter(|m| !models.iter().any(|x| x == m)) {
                models.push(m.to_string());
            }
            parts.push(Part::Call(call));
        }
        let ts = started.and_then(DateTime::<Utc>::from_timestamp_millis);
        turns.push(Turn { n: p + 1, id: String::new(), uuids: Vec::new(), segment: 1, kind: Kind::Phase, ts, parts, fork: None, reply: None });
    }
    let mut meta = pick(&run, META);
    meta.insert("runId".to_string(), json!(run_id));
    meta.insert("phases".to_string(), Value::Array(phase_meta));
    Ok(Doc {
        session_id: run_id,
        provider: Provider::Claude,
        title: str_of(&run, "workflowName").unwrap_or_else(|| "(untitled)".to_string()),
        path: record.to_path_buf(),
        cwd: None,
        git_branch: None,
        models,
        efforts: Vec::new(),
        file_bytes: std::fs::metadata(if record.is_dir() { dir.join("journal.jsonl") } else { record.to_path_buf() }).map_or(0, |m| m.len()),
        segments: 1,
        abandoned: 0,
        turns,
        origin: Origin { kind: DocKind::Workflow, meta, sections: sections(&run), ..Origin::default() },
        forked_from: None,
    })
}

fn agent_call(k: usize, slot: &Slot, dir: &Path, journal: &Journal) -> Call {
    let item = slot.item.cloned().unwrap_or_default();
    let id = slot.id.as_deref();
    let mut input = pick(&item, INPUT);
    if let Some(id) = id {
        input.insert("agentId".to_string(), json!(id));
    }
    if let Some(label) = id.and_then(|id| journal.labels.get(id)).filter(|_| !input.contains_key("label")) {
        input.insert("label".to_string(), json!(label));
    }
    let prompt = id.and_then(|id| first_prompt(&agent_file(dir, id))).or_else(|| str_of(&item, "promptPreview").map(|p| format!("{PROMPT_PREVIEW}\n{p}")));
    if let Some(prompt) = prompt {
        input.insert("prompt".to_string(), json!(prompt));
    }
    let state = str_of(&item, "state").unwrap_or_default();
    let text = match id.and_then(|id| journal.results.get(id)) {
        Some(v) => Some(text_of(v)),
        None => str_of(&item, "resultPreview").map(|p| format!("{RESULT_PREVIEW}\n{p}")).or_else(|| item.get("error").map(text_of)),
    };
    let result = text.map(|text| CallResult { text, is_error: FAILED.contains(&state.as_str()), images: 0 });
    Call { k, id: id.unwrap_or_default().to_string(), name: WORKFLOW_AGENT.to_string(), input: Value::Object(input), result }
}

fn agent_file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("agent-{id}.jsonl"))
}

/// What a run with no record (stopped, or still running) says of itself in its agents' dir `dir`: a stand-in
/// record whose phases are in the order agents first started in them (from the journal, else each agent's meta) and
/// whose agents are in the order they started, then the agent files the journal does not name.
pub(super) fn record_of(dir: &Path) -> Obj {
    let journal = Journal::read(&dir.join("journal.jsonl"));
    let mut agents: Vec<(String, Option<String>, Option<String>)> = journal.started.clone();
    for id in agent_ids(dir) {
        let meta = read_json(&agent_file(dir, &id).with_extension("meta.json")).unwrap_or_default();
        match agents.iter_mut().find(|a| a.0 == id) {
            Some(a) => a.2 = a.2.take().or_else(|| str_of(&meta, "workflowPhase")),
            None => agents.push((id, str_of(&meta, "description"), str_of(&meta, "workflowPhase"))),
        }
    }
    let mut phases: Vec<String> = Vec::new();
    for phase in agents.iter().filter_map(|a| a.2.clone()) {
        if !phases.contains(&phase) {
            phases.push(phase);
        }
    }
    let items: Vec<Value> = agents
        .iter()
        .enumerate()
        .map(|(i, (id, label, phase))| {
            let p = phase.as_ref().and_then(|ph| phases.iter().position(|x| x == ph)).map_or(0, |p| p + 1);
            json!({"type": "workflow_agent", "index": i + 1, "phaseIndex": p, "agentId": id, "label": label})
        })
        .collect();
    let run_id = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let phases: Vec<Value> = phases.into_iter().map(|title| json!({ "title": title })).collect();
    let run = json!({"runId": run_id, "status": NO_RECORD, "agentCount": items.len(), "phases": phases, "workflowProgress": items});
    run.as_object().cloned().unwrap_or_default()
}

/// The status of a run known only from its agents' dir.
pub const NO_RECORD: &str = "no run record";

/// What a run's journal says each agent was called and returned last.
#[derive(Default)]
struct Journal {
    labels: HashMap<String, String>,
    results: HashMap<String, Value>,
    /// Each agent as it first started: its id, label and phase.
    started: Vec<(String, Option<String>, Option<String>)>,
}

impl Journal {
    fn read(path: &Path) -> Journal {
        let mut j = Journal::default();
        let Ok(file) = std::fs::File::open(path) else { return j };
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            let Ok(Value::Object(o)) = serde_json::from_str::<Value>(&line) else { continue };
            let Some(id) = str_of(&o, "agentId") else { continue };
            match o.get("type").and_then(Value::as_str) {
                Some("started") => {
                    if !j.started.iter().any(|s| s.0 == id) {
                        j.started.push((id.clone(), str_of(&o, "label"), str_of(&o, "phase")));
                    }
                    if let Some(label) = str_of(&o, "label") {
                        j.labels.insert(id, label);
                    }
                }
                Some("result") => {
                    j.results.insert(id, o.get("result").cloned().unwrap_or(Value::Null));
                }
                _ => {}
            }
        }
        j
    }
}

/// The user's lines an agent's transcript opens with, before its first reply: its whole prompt, including the frame a
/// workflow wraps it in.
fn first_prompt(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut texts: Vec<String> = Vec::new();
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        match v.get("type").and_then(Value::as_str) {
            Some("user") => {}
            Some("assistant") => break,
            _ => continue,
        }
        match v.pointer("/message/content") {
            Some(Value::String(s)) => texts.push(s.clone()),
            Some(Value::Array(blocks)) => texts.extend(
                blocks
                    .iter()
                    .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|b| b.get("text").and_then(Value::as_str).map(str::to_string)),
            ),
            _ => {}
        }
    }
    texts.retain(|t| !t.trim().is_empty());
    (!texts.is_empty()).then(|| texts.join("\n\n"))
}

/// A string as written; anything else as indented JSON.
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        v => serde_json::to_string_pretty(v).unwrap_or_default(),
    }
}

/// The run's named texts that are not turns, each only when the record has it.
pub fn sections(run: &Obj) -> Vec<Section> {
    let logs = run.get("logs").and_then(Value::as_array).filter(|l| !l.is_empty()).map(|l| {
        let lines: Vec<String> = l.iter().map(text_of).collect();
        lines.join("\n")
    });
    let field = |k: &str| run.get(k).filter(|v| !v.is_null()).map(text_of);
    SECTIONS
        .into_iter()
        .filter_map(|name| {
            let text = if name == "logs" { logs.clone() } else { field(name) };
            Some(Section { name: name.to_string(), text: text.filter(|t| !t.trim().is_empty())? })
        })
        .collect()
}

#[cfg(test)]
mod tests;
