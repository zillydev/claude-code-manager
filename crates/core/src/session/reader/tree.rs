//! `tree`: a document's children with the call that started each, its scoped address, kind, model and stats. A
//! session lists its workflow runs, swarm, teammates and subagents (nested under the agent that started them); a
//! workflow run lists its phases and their agents.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value;

use super::about::{agent_stats, count_line, run_line, short, Kin};
use super::family::{links, spawn_at, Child, Counts};
use super::stats::{self, Stats, Totals};
use super::workflow::NO_RECORD;
use super::paging::emit_lines;
use super::view::{chars, Opts};
use super::{fmt_tok, one_line, tok, Doc, DocKind, Part};
use crate::store::agy::swarm::read_board;
use crate::store::par;

/// Child transcripts opened at once: each is read whole, so memory sets the limit.
pub(super) const WORKERS: usize = 8;

#[derive(Debug, Serialize)]
pub struct Tree {
    pub addr: String,
    pub kind: &'static str,
    pub title: String,
    /// Every descendant, by kind.
    pub children: Counts,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub workflows: Vec<Run>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swarm: Option<Swarm>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub teammates: Vec<Agent>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<Agent>,
    /// A workflow run's phases.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub phases: Vec<Phase>,
}

/// A workflow run, summed from its run record.
#[derive(Debug, Serialize)]
pub struct Run {
    pub addr: String,
    pub id: String,
    pub spawn: Option<String>,
    pub name: Option<String>,
    pub status: Option<String>,
    pub phases: usize,
    pub agents: Option<u64>,
    pub tokens: Option<u64>,
    pub tool_calls: Option<u64>,
    pub duration_ms: Option<u64>,
    pub summary: Option<String>,
    #[serde(skip)]
    line: String,
}

#[derive(Debug, Serialize)]
pub struct Swarm {
    pub addr: String,
    pub swarm_id: Option<String>,
    pub title: Option<String>,
    pub goal: Option<String>,
    /// The session that runs the swarm, when this one holds a fork's copy of it.
    pub inherited_from: Option<String>,
    pub briefs: usize,
    pub posts: usize,
    /// Estimated tokens of the board's text.
    pub board_tokens: usize,
    #[serde(skip)]
    board_chars: usize,
    pub members: Vec<Agent>,
}

/// A conversation child: a subagent, teammate or swarm worker.
#[derive(Debug, Serialize)]
pub struct Agent {
    pub addr: String,
    pub kind: &'static str,
    pub id: String,
    pub name: Option<String>,
    pub role: Option<String>,
    pub spawn: Option<String>,
    pub model: Option<String>,
    pub state: Option<String>,
    pub turns: Option<usize>,
    pub calls: Option<usize>,
    pub failed: Option<usize>,
    /// Why its transcript could not be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Agent>,
}

#[derive(Debug, Serialize)]
pub struct Phase {
    pub n: usize,
    pub heading: String,
    pub agents: Vec<RunAgent>,
}

/// One agent of a workflow run, from its run record.
#[derive(Debug, Serialize)]
pub struct RunAgent {
    pub call: String,
    /// `None` for an agent queued with no agentId, which has no files to open.
    pub addr: Option<String>,
    pub id: Option<String>,
    pub label: Option<String>,
    pub model: Option<String>,
    pub state: Option<String>,
    pub tool_calls: Option<u64>,
    pub tokens: Option<u64>,
    pub duration_ms: Option<u64>,
}

/// The call that started a child: call k of turn #n, or turn #n itself when k is 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Spawn {
    n: usize,
    k: usize,
}

impl Spawn {
    fn addr(self) -> String {
        spawn_at(self.n, self.k)
    }
}

/// Siblings in the order their spawning calls ran; those with none last, as listed.
fn by_spawn<'a>(mut list: Vec<&'a Child>, spawns: &HashMap<String, Spawn>) -> Vec<&'a Child> {
    list.sort_by_key(|c| spawns.get(&c.id).map_or((1, Spawn { n: 0, k: 0 }), |s| (0, *s)));
    list
}

/// What reading a child's transcript found.
#[derive(Default)]
struct Read {
    stats: Option<Stats>,
    /// The call in it that started each child, by child id.
    spawns: HashMap<String, Spawn>,
    error: Option<String>,
}

fn spawns_in(doc: &Doc, kin: &Kin) -> HashMap<String, Spawn> {
    links(doc, &kin.family).into_iter().map(|(id, (turn, k))| (id, Spawn { n: doc.turns[turn].n, k })).collect()
}

/// A child's stats, and its whole document only when it started children of its own.
fn read(c: &Child, kin: &Kin) -> Read {
    let stats = kin.family.transcript(c).and_then(stats::of);
    let parent = kin.children_of(&c.id).into_iter().any(is_conversation);
    let spawns = if parent { kin.family.open_child(c, None).map(|d| spawns_in(&d, kin)).unwrap_or_default() } else { HashMap::new() };
    match stats {
        Ok(stats) => Read { stats: Some(stats), spawns, error: None },
        Err(e) => Read { error: Some(e.to_string()), ..Read::default() },
    }
}

/// `doc`'s children; `name` is what the command was given for it.
pub fn build(doc: &Doc, kin: &Kin, name: &str) -> Tree {
    let mut tree = Tree {
        addr: name.to_string(),
        kind: doc.origin.kind.as_str(),
        title: doc.title.clone(),
        children: kin.counts(),
        workflows: Vec::new(),
        swarm: None,
        teammates: Vec::new(),
        subagents: Vec::new(),
        phases: Vec::new(),
    };
    if doc.origin.kind == DocKind::Workflow {
        tree.phases = phases(doc, kin);
        return tree;
    }
    let top = spawns_in(doc, kin);
    let own = by_spawn(kin.children(), &top);
    // Every conversation below the document, read in parallel; a workflow's agents are summed from its record.
    let mut agents: Vec<&Child> = Vec::new();
    let mut todo: Vec<&Child> = own.iter().copied().filter(|c| is_conversation(c)).collect();
    while let Some(c) = todo.pop() {
        agents.push(c);
        todo.extend(kin.children_of(&c.id).into_iter().filter(|c| is_conversation(c)));
    }
    let reads: HashMap<&str, Read> = agents
        .iter()
        .map(|c| c.id.as_str())
        .zip(par::map(&agents, WORKERS, |c| read(c, kin)))
        .collect();
    let row = |c: &Child, spawns: &HashMap<String, Spawn>| agent_row(c, spawns, &reads, kin);
    let workers: Vec<Agent> = own.iter().filter(|c| c.kind == DocKind::SwarmWorker && !c.inherited).map(|c| row(c, &top)).collect();
    for c in &own {
        match c.kind {
            DocKind::Workflow => tree.workflows.push(run_row(c, &top, kin)),
            DocKind::SwarmBoard => tree.swarm = Some(swarm_row(c, kin)),
            DocKind::Teammate => tree.teammates.push(row(c, &top)),
            DocKind::Subagent => tree.subagents.push(row(c, &top)),
            _ => {}
        }
    }
    match tree.swarm.as_mut().filter(|s| s.inherited_from.is_none()) {
        Some(swarm) => swarm.members = workers,
        // Workers whose manifests outlived their swarm dir have no board to sit under.
        None => tree.subagents.extend(workers),
    }
    tree
}

fn is_conversation(c: &Child) -> bool {
    matches!(c.kind, DocKind::Subagent | DocKind::Teammate | DocKind::SwarmWorker) && !c.inherited
}

fn agent_row(c: &Child, spawns: &HashMap<String, Spawn>, reads: &HashMap<&str, Read>, kin: &Kin) -> Agent {
    let read = reads.get(c.id.as_str());
    let st = read.and_then(|r| r.stats.as_ref());
    let none: HashMap<String, Spawn> = HashMap::new();
    let inner = read.map_or(&none, |r| &r.spawns);
    Agent {
        addr: kin.family.addr(c),
        kind: c.kind.as_str(),
        id: c.id.clone(),
        name: c.name.clone(),
        role: c.role.clone(),
        spawn: spawns.get(&c.id).map(|s| s.addr()),
        model: c.model(st),
        state: c.state(st),
        turns: st.map(|s| s.turns),
        calls: st.map(|s| s.calls),
        failed: st.map(|s| s.failed),
        error: read.and_then(|r| r.error.clone()),
        children: by_spawn(kin.children_of(&c.id), inner).into_iter().filter(|k| is_conversation(k)).map(|k| agent_row(k, inner, reads, kin)).collect(),
    }
}

fn run_row(c: &Child, spawns: &HashMap<String, Spawn>, kin: &Kin) -> Run {
    let mut meta = c.meta.clone();
    // A run with no record is as big as its agents' transcripts say.
    if meta.get("status").and_then(Value::as_str) == Some(NO_RECORD) {
        let agents = kin.children_of(&c.id);
        let stats: Vec<Stats> = par::map(&agents, WORKERS, |a| kin.family.transcript(a).and_then(stats::of).ok()).into_iter().flatten().collect();
        Totals::of(&stats).fill(&mut meta);
    }
    let s = |k: &str| meta.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let u = |k: &str| meta.get(k).and_then(Value::as_u64);
    Run {
        addr: kin.family.addr(c),
        id: c.id.clone(),
        spawn: spawns.get(&c.id).map(|s| s.addr()),
        name: c.name.clone(),
        status: s("status"),
        phases: c.meta.get("phases").and_then(Value::as_array).map_or(0, Vec::len),
        agents: u("agentCount"),
        tokens: u("totalTokens"),
        tool_calls: u("totalToolCalls"),
        duration_ms: u("durationMs"),
        summary: s("summary"),
        line: run_line(&meta),
    }
}

/// The swarm and its board's size; its members are filled in by the caller.
fn swarm_row(board: &Child, kin: &Kin) -> Swarm {
    let s = |k: &str| board.meta.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let goal = board.meta.get("goal").and_then(|g| g.get("title")).and_then(Value::as_str).map(str::to_string);
    let mut swarm = Swarm {
        addr: kin.family.addr(board),
        swarm_id: s("swarm_id"),
        title: s("title"),
        goal,
        inherited_from: board.inherited.then(|| s("swarm_id")).flatten(),
        briefs: 0,
        posts: 0,
        board_tokens: 0,
        board_chars: 0,
        members: Vec::new(),
    };
    if board.inherited {
        return swarm;
    }
    let posts = read_board(&board.path);
    swarm.briefs = posts.iter().filter(|p| p.brief).count();
    swarm.posts = posts.len() - swarm.briefs;
    swarm.board_chars = posts.iter().map(|p| chars(&p.agent) + 2 + chars(&p.text)).sum();
    swarm.board_tokens = tok(swarm.board_chars);
    swarm
}

fn phases(doc: &Doc, kin: &Kin) -> Vec<Phase> {
    let child = |c: &super::Call| kin.family.agent_of(&doc.session_id, &c.id);
    // Model and calls come from the agent's transcript when there is one, as in the children view.
    let bare: Vec<&Child> = doc.model_calls().filter_map(child).collect();
    let read: HashMap<&str, Stats> = bare
        .iter()
        .map(|c| c.id.as_str())
        .zip(par::map(&bare, WORKERS, |c| kin.family.transcript(c).and_then(stats::of).ok()))
        .filter_map(|(id, s)| Some((id, s?)))
        .collect();
    doc.turns
        .iter()
        .map(|turn| {
            let heading = turn.parts.iter().find_map(|p| if let Part::Text(t) = p { Some(t.clone()) } else { None }).unwrap_or_default();
            let agents = turn
                .calls()
                .map(|c| {
                    let m = c.input.as_object().cloned().unwrap_or_default();
                    let s = |k: &str| m.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
                    let u = |k: &str| m.get(k).and_then(Value::as_u64);
                    let me = child(c);
                    let st = read.get(c.id.as_str());
                    RunAgent {
                        call: format!("{}.{}", turn.n, c.k),
                        addr: me.map(|me| kin.family.addr(me)),
                        id: Some(c.id.clone()).filter(|id| !id.is_empty()),
                        label: s("label"),
                        model: st.and_then(|_| me?.model(st)).or_else(|| s("model")),
                        state: s("state").or_else(|| me?.state(st)),
                        tool_calls: st.map(|s| s.calls as u64).or(u("toolCalls")),
                        tokens: u("tokens").or(st.and_then(Stats::total_tokens)),
                        duration_ms: u("durationMs").or(st.and_then(|s| s.duration_ms).map(|ms| ms.max(0) as u64)),
                    }
                })
                .collect();
            Phase { n: turn.n, heading, agents }
        })
        .collect()
}

/// The tree as text, with box-drawing branches, up to the budget.
pub fn text(tree: &Tree, o: &Opts) -> String {
    let lines = whole(tree, o).split_inclusive('\n').map(str::to_owned).collect();
    emit_lines(lines, o, "tree", "a child's address")
}

fn whole(tree: &Tree, o: &Opts) -> String {
    let mut out = format!("{} · {} · {}\n", tree.addr, tree.kind, one_line(&tree.title, 100));
    if !tree.phases.is_empty() {
        phases_text(&mut out, tree);
        out.push_str(&format!("\nnext     {} show {} <p.k> · {} read <agent addr>\n", o.cmd, o.session, o.cmd));
        return out;
    }
    let counts = count_line(&tree.children);
    if !counts.is_empty() {
        out.push_str(&format!("children {counts}\n"));
    }
    if !tree.workflows.is_empty() {
        out.push_str("\nworkflows\n");
        let rows: Vec<Vec<String>> =
            tree.workflows.iter().map(|r| vec![dash(&r.spawn), r.addr.clone(), r.line.clone()]).collect();
        let lines = columns(&rows);
        let summaries: Vec<Option<String>> = tree.workflows.iter().map(|r| r.summary.as_ref().map(|s| one_line(s, 120))).collect();
        branches(&mut out, "", lines.into_iter().zip(summaries).map(|(l, s)| (l, s.map(|s| vec![s]).unwrap_or_default())));
    }
    if let Some(s) = &tree.swarm {
        swarm_text(&mut out, s, o);
    }
    for (label, list) in [("teammates", &tree.teammates), ("subagents", &tree.subagents)] {
        if !list.is_empty() {
            out.push_str(&format!("\n{label}\n"));
            agents_text(&mut out, list, "");
        }
    }
    if tree.workflows.is_empty() && tree.swarm.is_none() && tree.teammates.is_empty() && tree.subagents.is_empty() {
        out.push_str("no children: no subagents, teammates, workflow runs or swarm started from it\n");
    } else {
        let runs = if tree.workflows.is_empty() { String::new() } else { format!(" · a run's agents: {} tree <workflow addr>", o.cmd) };
        out.push_str(&format!("\nnext     {} info <addr> · {} read <addr>{runs}\n", o.cmd, o.cmd));
    }
    out
}

fn swarm_text(out: &mut String, s: &Swarm, o: &Opts) {
    let title = s.title.clone().unwrap_or_else(|| "(untitled)".to_string());
    if let Some(owner) = &s.inherited_from {
        out.push_str(&format!("\nswarm    {} · {title} · inherited from {owner} → {} tree {}\n", s.addr, o.cmd, short(owner)));
        return;
    }
    let board = format!("{} posts ({} briefs · {} posts · {})", s.briefs + s.posts, s.briefs, s.posts, fmt_tok(s.board_chars));
    out.push_str(&format!("\nswarm    {} · {title} · {board}\n", s.addr));
    if let Some(goal) = &s.goal {
        out.push_str(&format!("goal     {}\n", one_line(goal, 160)));
    }
    agents_text(out, &s.members, "");
}

fn agents_text(out: &mut String, list: &[Agent], indent: &str) {
    let rows: Vec<Vec<String>> = list.iter().map(|a| vec![dash(&a.spawn), a.addr.clone(), agent_facts(a)]).collect();
    let lines = columns(&rows);
    for (i, (a, line)) in list.iter().zip(lines).enumerate() {
        let (branch, below) = fork(i, list.len());
        out.push_str(&format!("{indent}{branch}{line}\n"));
        if !a.children.is_empty() {
            agents_text(out, &a.children, &format!("{indent}{below}"));
        }
    }
}

fn agent_facts(a: &Agent) -> String {
    let mut facts: Vec<String> = vec![a.kind.to_string()];
    if a.kind == DocKind::SwarmWorker.as_str() {
        facts.push(short(&a.id));
    }
    let role = a.role.clone().filter(|r| a.kind != DocKind::SwarmWorker.as_str() && Some(r) != a.name.as_ref());
    facts.extend([role, a.name.clone().filter(|_| a.kind == DocKind::Subagent.as_str()), a.state.clone(), a.model.clone()].into_iter().flatten());
    match (&a.error, a.turns) {
        (Some(e), _) => facts.push(format!("not read: {}", one_line(e, 100))),
        (None, Some(turns)) => {
            let plural = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
            facts.push(format!("{} · {}", plural(turns, "turn"), plural(a.calls.unwrap_or(0), "call")));
            if let Some(f) = a.failed.filter(|f| *f > 0) {
                facts.push(format!("{f} failed"));
            }
        }
        (None, None) => {}
    }
    facts.join(" · ")
}

fn phases_text(out: &mut String, tree: &Tree) {
    for (i, p) in tree.phases.iter().enumerate() {
        let (branch, below) = fork(i, tree.phases.len());
        out.push_str(&format!("{branch}#{} {}\n", p.n, p.heading));
        let rows: Vec<Vec<String>> = p
            .agents
            .iter()
            .map(|a| {
                let mut stats = serde_json::Map::new();
                for (k, v) in [("toolCalls", a.tool_calls), ("tokens", a.tokens), ("durationMs", a.duration_ms)] {
                    if let Some(v) = v {
                        stats.insert(k.to_string(), v.into());
                    }
                }
                let opt = |s: &Option<String>| s.clone().unwrap_or_else(|| "-".to_string());
                vec![a.call.clone(), opt(&a.addr), opt(&a.label), opt(&a.model), opt(&a.state), agent_stats(&stats).unwrap_or_default()]
            })
            .collect();
        branches(out, below, columns(&rows).into_iter().map(|l| (l, Vec::new())));
    }
}

/// `lines` as branches under `indent`, each with its continuation lines.
fn branches(out: &mut String, indent: &str, lines: impl ExactSizeIterator<Item = (String, Vec<String>)>) {
    let n = lines.len();
    for (i, (line, more)) in lines.enumerate() {
        let (branch, below) = fork(i, n);
        out.push_str(&format!("{indent}{branch}{line}\n"));
        for m in more {
            out.push_str(&format!("{indent}{below}   {m}\n"));
        }
    }
}

/// The branch of the ith of n siblings, and what the lines below it start with.
fn fork(i: usize, n: usize) -> (&'static str, &'static str) {
    if i + 1 == n {
        ("└─ ", "   ")
    } else {
        ("├─ ", "│  ")
    }
}

/// Each row's cells joined, every column but the last padded to its widest cell.
fn columns(rows: &[Vec<String>]) -> Vec<String> {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..cols).map(|i| rows.iter().filter_map(|r| r.get(i)).map(|c| chars(c)).max().unwrap_or(0)).collect();
    rows.iter()
        .map(|r| {
            let cells: Vec<String> = r
                .iter()
                .enumerate()
                .map(|(i, c)| if i + 1 == r.len() { c.clone() } else { format!("{c}{}", " ".repeat(widths[i] - chars(c))) })
                .collect();
            cells.join("  ").trim_end().to_string()
        })
        .collect()
}

fn dash(spawn: &Option<String>) -> String {
    spawn.clone().unwrap_or_else(|| "-".to_string())
}

pub fn json(tree: &Tree) -> Value {
    serde_json::to_value(tree).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests;
