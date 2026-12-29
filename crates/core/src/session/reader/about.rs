//! What `info` says about a document's place among its relatives: its kind, where it came from, and its children.

use std::collections::HashSet;

use serde_json::{json, Map, Value};

use super::family::{Child, Counts, Family};
use super::view::{commas, Opts};
use super::{one_line, tokens, Doc, DocKind};
use crate::store::paths::short_len;
use crate::store::Provider;

/// A document's relatives: the family it is a child of, and the children it has.
#[derive(Debug, Clone, Default)]
pub struct Kin {
    /// The family the document belongs to as a child; `None` for a top-level session.
    pub parent: Option<Family>,
    /// The family its own children are in.
    pub family: Family,
    /// Which child of `family` the document is; `None` when its children are all of `family`'s.
    pub of: Option<String>,
}

impl Kin {
    /// `doc`'s relatives, given the family it was opened as a child of.
    pub fn new(doc: &Doc, parent: Option<Family>) -> Kin {
        let Some(parent) = parent else { return Kin { parent: None, family: Family::of(doc), of: None } };
        match doc.origin.kind {
            DocKind::SwarmBoard => Kin { parent: Some(parent), ..Kin::default() },
            // An agent's children are in its session's family, beside it; an Antigravity child has its own.
            _ if doc.provider != Provider::Agy => {
                let of = parent.children.iter().find(|c| is(c, doc)).map(|c| c.id.clone());
                Kin { family: parent.clone(), parent: Some(parent), of }
            }
            _ => Kin { family: Family::of(doc), parent: Some(parent), of: None },
        }
    }

    /// The children the document started itself, inherited ones included.
    pub fn children(&self) -> Vec<&Child> {
        if let Some(id) = &self.of {
            return self.children_of(id);
        }
        let f = &self.family;
        // A subagent another agent started, and a workflow's agent, sit under them.
        f.children.iter().filter(|c| c.workflow.is_none() && c.parent_agent.as_deref().is_none_or(|p| f.get(p).is_none())).collect()
    }

    /// The children `agent` started: those naming it as their parent agent or workflow run.
    pub fn children_of<'a>(&'a self, agent: &str) -> Vec<&'a Child> {
        // Never the document itself, so a parentAgentId loop through it ends.
        let under = |c: &&Child| {
            (c.parent_agent.as_deref() == Some(agent) || c.workflow.as_deref() == Some(agent)) && Some(c.id.as_str()) != self.of.as_deref()
        };
        self.family.children.iter().filter(under).collect()
    }

    /// Every descendant, each before its own children, leaving out what a fork inherited.
    pub fn descendants(&self) -> Vec<&Child> {
        let mut all: Vec<&Child> = Vec::new();
        // By identity: a workflow agent and a subagent can share an agentId.
        let mut seen: HashSet<*const Child> = HashSet::new();
        let mut todo: Vec<&Child> = self.children().into_iter().rev().collect();
        while let Some(c) = todo.pop() {
            // A parentAgentId loop must not walk forever.
            if seen.insert(c) {
                all.push(c);
                let mut kids = self.children_of(&c.id);
                kids.sort_by_key(|k| call_of(k));
                todo.extend(kids.into_iter().rev());
            }
        }
        // A whole family is the document's: an agent of a run with no record, under nothing, is still below it.
        if self.of.is_none() {
            all.extend(self.family.children.iter().filter(|c| !seen.contains(&std::ptr::from_ref(*c))));
        }
        all.retain(|c| !c.inherited);
        all
    }

    pub fn counts(&self) -> Counts {
        Counts::of(self.descendants())
    }

    /// The session whose swarm the document's `brain/` holds a copy of.
    pub fn inherited_swarm(&self) -> Option<&str> {
        self.family.inherited_from.as_deref().filter(|_| self.of.is_none())
    }

    /// The child the document is in its parent's family.
    pub fn me(&self, doc: &Doc) -> Option<&Child> {
        self.parent.as_ref()?.children.iter().find(|c| is(c, doc))
    }

    /// `#n.k` of the call that started the document, read from its spawner's transcript.
    pub fn spawn(&self, doc: &Doc) -> Option<String> {
        let (f, me) = (self.parent.as_ref()?, self.me(doc)?);
        f.spawn_in(me, &f.spawner(me)?)
    }
}

/// Whether `c` is the child `doc` was opened from: same kind, and same file (a Claude Code agent's transcript names
/// its session, not itself) or, for an Antigravity conversation, same id.
fn is(c: &Child, doc: &Doc) -> bool {
    c.kind == doc.origin.kind && (c.path == doc.path || c.id.eq_ignore_ascii_case(&doc.session_id))
}

/// A workflow agent's `p.k` in its run, as numbers that sort in run order; past every call for any other child.
fn call_of(c: &Child) -> (usize, usize) {
    let call = c.meta.get("call").and_then(Value::as_str).and_then(|s| s.split_once('.'));
    call.and_then(|(p, k)| Some((p.parse().ok()?, k.parse().ok()?))).unwrap_or((usize::MAX, usize::MAX))
}

/// `7 workflows (99 agents) · 1 subagent`, or empty for a document with no children.
pub fn count_line(c: &Counts) -> String {
    let n = |count: usize, one: &str, many: &str| format!("{} {}", commas(count), if count == 1 { one } else { many });
    let mut parts: Vec<String> = Vec::new();
    if c.workflows > 0 {
        parts.push(format!("{} ({})", n(c.workflows, "workflow", "workflows"), n(c.workflow_agents, "agent", "agents")));
    } else if c.workflow_agents > 0 {
        parts.push(n(c.workflow_agents, "workflow agent", "workflow agents"));
    }
    for (count, one, many) in [
        (c.subagents, "subagent", "subagents"),
        (c.teammates, "teammate", "teammates"),
        (c.swarm_workers, "swarm worker", "swarm workers"),
        (c.board_posts, "board post", "board posts"),
    ] {
        if count > 0 {
            parts.push(n(count, one, many));
        }
    }
    parts.join(" · ")
}

/// `info`'s `children` line, naming the command that lists them.
pub(super) fn children(kin: &Kin, o: &Opts) -> String {
    let mut line = count_line(&kin.counts());
    if let Some(owner) = kin.inherited_swarm() {
        let sep = if line.is_empty() { "" } else { " · " };
        line.push_str(&format!("{sep}a swarm inherited from {}", short(owner)));
    }
    if line.is_empty() {
        return String::new();
    }
    format!("children {line} → {} tree {}\n", o.cmd, o.session)
}

pub(super) fn children_json(kin: &Kin) -> Value {
    let c = kin.counts();
    let mut out = json!({
        "subagents": c.subagents,
        "teammates": c.teammates,
        "workflows": c.workflows,
        "workflow_agents": c.workflow_agents,
        "swarm_workers": c.swarm_workers,
        "board_posts": c.board_posts,
    });
    if let Some(owner) = kin.inherited_swarm() {
        out["inherited_swarm"] = json!(owner);
    }
    out
}

pub(super) fn origin_json(doc: &Doc) -> Value {
    let o = &doc.origin;
    if o.kind == DocKind::Session {
        return Value::Null;
    }
    json!({ "addr": o.addr, "parent": o.parent, "spawn": o.spawn, "meta": o.meta })
}

/// `info`'s `kind` line and the lines of the kind's metadata that say what the document is.
pub(super) fn origin(doc: &Doc, o: &Opts) -> String {
    let (cmd, name) = (&o.cmd, &o.session);
    let og = &doc.origin;
    let mut out = format!("kind     {}\n", og.kind.as_str());
    if og.kind == DocKind::Session {
        return out;
    }
    let m = &og.meta;
    let s = |k: &str| m.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let u = |k: &str| m.get(k).and_then(Value::as_u64);
    let mut line = |label: &str, facts: Vec<Option<String>>| {
        let facts: Vec<String> = facts.into_iter().flatten().collect();
        if !facts.is_empty() {
            out.push_str(&format!("{label:<8} {}\n", facts.join(" · ")));
        }
    };
    let spawned = og.spawn.as_ref().map(|at| match s("parentAgentId") {
        Some(agent) => format!("spawned at {at} in agent {}", short(&agent)),
        None => format!("spawned at {at}"),
    });
    line("parent", vec![og.parent.clone(), spawned]);
    match og.kind {
        DocKind::Subagent => {
            let depth = u("spawnDepth").map(|d| format!("depth {d}"));
            let skill = s("forkedSkill").map(|k| format!("forked skill {k}"));
            line("agent", vec![s("agentType").or(s("role")), s("name"), s("typeName"), state_of(m), depth, skill]);
            line("about", vec![s("description").map(|d| one_line(&d, 100))]);
            line("worktree", vec![s("worktreePath")]);
        }
        DocKind::Teammate => {
            let runs = s("spawnedAgentType").map(|t| format!("runs as {t}"));
            line("teammate", vec![s("name"), s("teamName").map(|t| format!("team {t}")), s("color"), runs]);
        }
        DocKind::WorkflowAgent => {
            let call = s("call").map(|c| format!("call {c}"));
            line("workflow", vec![s("workflow"), call, s("phaseTitle").map(|p| format!("phase {p}")), s("label")]);
            line("run", vec![s("state"), s("model"), u("attempt").filter(|a| *a > 1).map(|a| format!("attempt {a}")), agent_stats(m)]);
        }
        DocKind::SwarmWorker => {
            let workspace = s("workspace_mode").map(|w| format!("{w} workspace"));
            line("swarm", vec![s("swarm_id").map(|id| short(&id)), s("name"), s("role"), s("model"), workspace]);
            let read = u("last_read_seq").map(|n| format!("read up to #{n}"));
            let killed = m.get("killed").and_then(Value::as_bool).filter(|k| *k).map(|_| "killed".to_string());
            line("state", vec![state_of(m), read, killed]);
        }
        DocKind::Workflow => {
            line("workflow", vec![Some(run_line(m))]);
            line("summary", vec![s("summary").map(|t| one_line(&t, 200))]);
            let names: Vec<&str> = og.sections.iter().map(|s| s.name.as_str()).collect();
            let show = (!names.is_empty()).then(|| format!("{} → {cmd} show {name} <section>", names.join(" · ")));
            line("sections", vec![show]);
        }
        DocKind::SwarmBoard => {
            let created = s("created_at").map(|t| format!("created {t}"));
            line("swarm", vec![s("swarm_id").map(|id| short(&id)), s("title"), created, s("backend")]);
            line("goal", vec![m.get("goal").and_then(|g| g.get("title")).and_then(Value::as_str).map(str::to_string)]);
            line("members", vec![members(m)]);
            line("copy", vec![s("inherited_from").map(|id| format!("inherited from {id}: its workers and posts belong to that session"))]);
            line("warning", vec![s("warning")]);
        }
        DocKind::Session => {}
    }
    out
}

/// `review-pr2155 · completed in 15m · 2 phases · 28 agents · 1.2M tok · 700 calls`, from a run's metadata.
pub fn run_line(m: &Map<String, Value>) -> String {
    let s = |k: &str| m.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let u = |k: &str| m.get(k).and_then(Value::as_u64);
    let status = match (s("status"), u("durationMs")) {
        (Some(st), Some(ms)) => Some(format!("{st} in {}", duration(ms))),
        (Some(st), None) => Some(st.to_string()),
        (None, ms) => ms.map(duration),
    };
    let phases = m.get("phases").and_then(Value::as_array).map(|p| {
        let named = p.iter().filter(|p| p.get("title").and_then(Value::as_str) != Some(super::workflow::NO_PHASE)).count();
        format!("{named} phase{}", if named == 1 { "" } else { "s" })
    });
    let facts = [
        s("workflowName").map(str::to_string),
        status,
        phases,
        u("agentCount").map(|n| format!("{n} agent{}", if n == 1 { "" } else { "s" })),
        u("totalTokens").map(tokens),
        u("totalToolCalls").map(|n| format!("{} calls", commas(n as usize))),
    ];
    facts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// `25 calls · 1.2K tok · 240s`, from a workflow agent's run fields.
pub fn agent_stats(m: &Map<String, Value>) -> Option<String> {
    let u = |k: &str| m.get(k).and_then(Value::as_u64);
    let facts: Vec<String> = [
        u("toolCalls").map(|n| format!("{n} calls")),
        u("tokens").map(tokens),
        u("durationMs").map(|ms| format!("{}s", (ms + 500) / 1000)),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!facts.is_empty()).then(|| facts.join(" · "))
}

/// A swarm member's roster `phase`, else its manifest's `state` without the `SUBAGENT_STATE_` prefix.
pub fn state_of(m: &Map<String, Value>) -> Option<String> {
    let s = |k: &str| m.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    s("phase").or_else(|| s("state").map(|st| st.strip_prefix("SUBAGENT_STATE_").unwrap_or(st))).map(str::to_string)
}

fn members(m: &Map<String, Value>) -> Option<String> {
    let names: Vec<&str> = m.get("members")?.as_array()?.iter().filter_map(|e| e.get("name")?.as_str()).collect();
    const LIST: usize = 6;
    let more = names.len().saturating_sub(LIST);
    let more = if more > 0 { format!(", +{more} more") } else { String::new() };
    Some(format!("{}: {}{more}", names.len(), names[..names.len().min(LIST)].join(", ")))
}

/// `45s`, `15m`, `2h 5m`.
pub fn duration(ms: u64) -> String {
    let s = (ms + 500) / 1000;
    let m = (s + 30) / 60;
    match s {
        0..90 => format!("{s}s"),
        90..5400 => format!("{m}m"),
        _ => format!("{}h {}m", m / 60, m % 60),
    }
}

/// An id's first [`short_len`] characters (`wf_` and 8 for a workflow run).
pub fn short(id: &str) -> String {
    let n = short_len(id) + if id.starts_with("wf_") { 3 } else { 0 };
    id.chars().take(n).collect()
}

#[cfg(test)]
mod tests;
