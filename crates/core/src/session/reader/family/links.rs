//! Which call in a session spawned each of its children, from what the call's result says it started; a forked
//! skill is linked to the `Skill` call that forked it, else to the command turn that launched it.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

use super::{Child, Family};
use crate::session::reader::tool::WORKFLOW_AGENT;
use crate::session::reader::{Doc, DocKind, Op};
use crate::store::Provider;

/// Each child's spawning call, by child id: (index into [`Doc::turns`], the call's `k`, 0 for a turn). A child is
/// linked by the first spawn call whose result names it (`agentId: a…`, `Run ID: wf_…`, an Agy `"conversationId"` or
/// swarm `add`'s `"conversation_id"`), else by the call id its meta records; a forked skill by the `Skill` call whose
/// result forked it, else by its launch's turn.
pub fn links(doc: &Doc, family: &Family) -> HashMap<String, (usize, usize)> {
    static NAMED: OnceLock<Option<Regex>> = OnceLock::new();
    let named = NAMED
        .get_or_init(|| {
            Regex::new(r#"\bagent(?:Id|_id):\s*"?(a[\w-]+)|Run ID:\s*(wf_[\w-]+)|"conversation(?:Id|_id)"\s*:\s*"([0-9a-fA-F-]{36})""#).ok()
        })
        .as_ref();
    static ADDED: OnceLock<Option<Regex>> = OnceLock::new();
    let added = ADDED.get_or_init(|| Regex::new(r#""status"\s*:\s*"added""#).ok()).as_ref();
    let mut out: HashMap<String, (usize, usize)> = HashMap::new();
    if family.is_empty() {
        return out;
    }
    let by_call: HashMap<&str, &str> =
        family.children.iter().filter_map(|c| Some((c.tool_use_id.as_deref()?, c.id.as_str()))).collect();
    for (i, turn) in doc.turns.iter().enumerate() {
        for c in turn.calls() {
            let text = c.result.as_ref().map_or("", |r| r.text.as_str());
            let spawns = match c.op() {
                // A workflow document's agent calls are its own agents, whose results quote any text.
                Some(Op::Agent | Op::Workflow) => c.name != WORKFLOW_AGENT,
                // Other swarm calls (`swarm_wait`, a roster listing) name workers they did not start.
                Some(Op::Swarm) => c.name == "swarm" && added.is_some_and(|re| re.is_match(text)),
                _ => false,
            };
            if !spawns {
                continue;
            }
            let ids = named
                .into_iter()
                .flat_map(|re| re.captures_iter(text))
                .filter_map(|m| m.iter().skip(1).flatten().next().map(|g| g.as_str()));
            for id in ids.chain(by_call.get(c.id.as_str()).copied()) {
                // A workflow agent is started by its run, never by a call; its agentId can also name a subagent.
                let linkable = |ch: &&Child| ch.kind != DocKind::WorkflowAgent && ch.id.eq_ignore_ascii_case(id);
                if let Some(child) = family.children.iter().find(linkable) {
                    out.entry(child.id.clone()).or_insert((i, c.k));
                }
            }
        }
    }
    // No result text names a forked skill's agent: only the transcript's raw lines do, so they are read only when an
    // agent is still unlinked.
    let unlinked = |c: &Child| matches!(c.kind, DocKind::Subagent | DocKind::Teammate) && !out.contains_key(&c.id);
    if doc.provider == Provider::Claude && family.children.iter().any(unlinked) {
        let raw = forks(&doc.path);
        let calls: HashMap<&str, (usize, usize)> =
            doc.turns.iter().enumerate().flat_map(|(i, t)| t.calls().map(move |c| (c.id.as_str(), (i, c.k)))).collect();
        for (call, id) in &raw.skill_calls {
            if let (Some(at), Some(child)) = (calls.get(call.as_str()), family.get(id)) {
                out.entry(child.id.clone()).or_insert(*at);
            }
        }
        for (id, uuids) in &raw.launches {
            let turn = uuids.iter().find_map(|u| doc.turns.iter().position(|t| t.uuids.contains(u)));
            if let (Some(turn), Some(child)) = (turn, family.get(id)) {
                out.entry(child.id.clone()).or_insert((turn, 0));
            }
        }
    }
    out
}

/// The meta key a child launched as a forked skill carries: the skill's name.
pub(in crate::session::reader) const FORKED_SKILL: &str = "forkedSkill";

/// `#n.k` of call k of turn #n, or `#n` for a turn that started a child with no call.
pub fn spawn_at(n: usize, k: usize) -> String {
    if k == 0 {
        format!("#{n}")
    } else {
        format!("#{n}.{k}")
    }
}

/// What a Claude Code transcript's raw lines say of the skills it forked into agents.
#[derive(Default)]
struct Forks {
    /// A `Skill` call's id and the agentId its result's `toolUseResult` (`status: "forked"`) names.
    skill_calls: Vec<(String, String)>,
    /// Each `<forked-skill-launch>{"agentId": …}` of a `system/local_command` line: the agentId, and the uuids of the
    /// command line it answers and of its own line.
    launches: Vec<(String, Vec<String>)>,
}

fn forks(path: &Path) -> Forks {
    static LAUNCH: OnceLock<Option<Regex>> = OnceLock::new();
    let launch = LAUNCH.get_or_init(|| Regex::new(r"<forked-skill-launch>(\{.*?\})</forked-skill-launch>").ok()).as_ref();
    let mut out = Forks::default();
    let Ok(file) = std::fs::File::open(path) else { return out };
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let (launched, forked) = (line.contains("<forked-skill-launch>"), line.contains(r#""status":"forked""#));
        if !launched && !forked {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        if forked {
            let agent = v.pointer("/toolUseResult/agentId").and_then(Value::as_str).filter(|_| v.pointer("/toolUseResult/status").and_then(Value::as_str) == Some("forked"));
            let blocks = v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten();
            let call = blocks.filter_map(|b| b.get("tool_use_id")?.as_str()).next();
            if let (Some(call), Some(agent)) = (call, agent) {
                out.skill_calls.push((call.to_string(), agent.to_string()));
            }
        }
        let Some(content) = v.get("content").and_then(Value::as_str).filter(|_| launched) else { continue };
        let uuids: Vec<String> = ["parentUuid", "uuid"].iter().filter_map(|k| v.get(*k)?.as_str().map(str::to_string)).collect();
        for m in launch.into_iter().flat_map(|re| re.captures_iter(content)) {
            let id = serde_json::from_str::<Value>(&m[1]).ok().and_then(|o| o.get("agentId")?.as_str().map(str::to_string));
            out.launches.extend(id.map(|id| (id, uuids.clone())));
        }
    }
    out
}
