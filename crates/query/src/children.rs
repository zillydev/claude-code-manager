//! A session's children as rows: each conversation it started (subagent, teammate, workflow agent, swarm worker),
//! each workflow run, its swarm and its board's posts. A fork's copy of a swarm is one `swarms` row and nothing more:
//! the session running the swarm holds its workers and board.

use std::collections::HashMap;
use std::sync::OnceLock;

use anyhow::Result;
use regex::Regex;
use rusqlite::{params, Connection};
use serde_json::{Map, Value};

use claude_code_manager_core::session::reader::board::local_time;
use claude_code_manager_core::session::reader::family::{links, spawn_at, Child, Family};
use claude_code_manager_core::session::reader::stats::{self, Stats, Totals};
use claude_code_manager_core::session::reader::{workflow, Doc, DocKind};
use claude_code_manager_core::store::agy::swarm::read_board;
use claude_code_manager_core::store::agy::transcript;
use claude_code_manager_core::store::recorded::read_recorded;
use claude_code_manager_core::store::Provider;

use crate::rows::{add_tokens, content_key, iso, turn_text};
use crate::{derive, facts};

/// A family's conversations read by each thread, and the most threads one family takes.
const PER_THREAD: usize = 32;
const THREADS: usize = 4;
/// Characters of a run's result and error kept.
const HEAD: usize = 1200;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChildRow {
    /// Its handle in the session's scoped addresses, unique in the session.
    pub child: String,
    pub kind: &'static str,
    /// The handle of the agent or workflow run that started it; empty when the session did.
    pub parent: String,
    /// A workflow agent's run.
    pub workflow: String,
    /// The session's call that started it, `#n.k`, or the turn that launched a forked skill, `#n`; a workflow agent's
    /// own `#p.k` in its run; empty when no call names it.
    pub call_at: String,
    pub name: Option<String>,
    pub role: Option<String>,
    pub model: Option<String>,
    pub state: Option<String>,
    /// `None` where its transcript is missing or unreadable, and its run's record does not say.
    pub turns: Option<usize>,
    pub calls: Option<usize>,
    pub failed: Option<usize>,
    /// input, output, cache write, cache read.
    pub tokens: [Option<u64>; 4],
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct WorkflowRow {
    pub wf: String,
    pub call_at: String,
    pub name: Option<String>,
    pub status: Option<String>,
    pub summary: Option<String>,
    pub model: Option<String>,
    pub phases: usize,
    pub agents: Option<u64>,
    pub calls: Option<u64>,
    pub tokens: Option<u64>,
    pub duration_ms: Option<u64>,
    pub error: Option<String>,
    pub result_head: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SwarmRow {
    pub swarm_id: Option<String>,
    pub title: Option<String>,
    pub goal: Option<String>,
    pub members: usize,
    pub posts: usize,
    /// A fork's copy of the swarm `swarm_id` runs.
    pub inherited: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BoardRow {
    pub seq: u64,
    pub ts: Option<String>,
    pub kind: &'static str,
    pub agent: String,
    /// The `@names` its text mentions, space-separated.
    pub mentions: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChildRows {
    pub children: Vec<ChildRow>,
    /// The content keys of the children's turns, where a fork of a child copies them.
    pub keys: Vec<i64>,
    pub workflows: Vec<WorkflowRow>,
    pub swarms: Vec<SwarmRow>,
    pub board: Vec<BoardRow>,
}

pub(crate) fn is_conversation(kind: DocKind) -> bool {
    matches!(kind, DocKind::Subagent | DocKind::Teammate | DocKind::WorkflowAgent | DocKind::SwarmWorker)
}

/// The rows of `doc`'s family, each conversation's transcript read once.
pub fn of(doc: &Doc, family: &Family) -> ChildRows {
    let mut rows = ChildRows::default();
    if family.is_empty() {
        return rows;
    }
    let mut spawns = spawn_calls(doc, family, None);
    // A child another agent started was started by a call in that agent's transcript, as `tree` reads it.
    let spawners: Vec<&Child> = family
        .children
        .iter()
        .filter(|c| is_conversation(c.kind) && family.children.iter().any(|k| k.parent_agent.as_deref() == Some(c.id.as_str())))
        .collect();
    for agent in spawners {
        if let Ok(agent_doc) = family.open_child(agent, None) {
            spawns.extend(spawn_calls(&agent_doc, family, Some(&agent.id)));
        }
    }
    // A workflow agent's call is its `p.k` in its run; its agentId can also name a subagent a call spawned.
    let call_at = |c: &Child| match c.kind {
        DocKind::WorkflowAgent => s(&c.meta, "call").map(|pk| format!("#{pk}")).unwrap_or_default(),
        _ => spawns.get(&c.id).cloned().unwrap_or_default(),
    };
    let short = |id: &str| family.get(id).map_or_else(|| id.to_string(), |c| c.short.clone());
    let agents: Vec<&Child> = family.children.iter().filter(|c| !c.inherited && is_conversation(c.kind)).collect();
    let (stats, keys): (Vec<_>, Vec<_>) = read_all(&agents, doc.provider).into_iter().unzip();
    rows.keys = keys.concat();
    let mut runs: HashMap<&str, Vec<&Stats>> = HashMap::new();
    for (c, st) in agents.iter().zip(&stats) {
        if let (Some(run), Some(st)) = (c.workflow.as_deref(), st) {
            runs.entry(run).or_default().push(st);
        }
    }
    for c in &family.children {
        match c.kind {
            DocKind::Workflow => rows.workflows.push(workflow_row(c, call_at(c), runs.get(c.id.as_str()).map(|s| Totals::of(s.iter().copied())))),
            DocKind::SwarmBoard => {
                rows.swarms.push(swarm_row(c));
                if !c.inherited {
                    rows.board = board_rows(c);
                }
            }
            _ => {}
        }
    }
    for (c, stats) in agents.into_iter().zip(stats) {
        let parent = c.parent_agent.as_deref().or(c.workflow.as_deref()).map(short);
        rows.children.push(child_row(c, stats, call_at(c), parent, c.workflow.as_deref().map(short)));
    }
    rows
}

/// `#n.k` in `spawner` of the call that started each child it started: the session's own children when `agent` is
/// `None`, else the children whose parent agent is `agent`.
fn spawn_calls(spawner: &Doc, family: &Family, agent: Option<&str>) -> HashMap<String, String> {
    let started = |id: &str| agent.is_none() || family.get(id).is_some_and(|c| c.parent_agent.as_deref() == agent);
    links(spawner, family).into_iter().filter(|(id, _)| started(id)).map(|(id, (turn, k))| (id, spawn_at(spawner.turns[turn].n, k))).collect()
}

/// Each conversation's stats and its turns' content keys, in order; no stats for one whose transcript is missing or
/// unreadable.
fn read_all(agents: &[&Child], provider: Provider) -> Vec<(Option<Stats>, Vec<i64>)> {
    let read = |c: &&Child| match provider {
        Provider::Claude => (stats::claude(&c.path).ok(), Vec::new()),
        Provider::Agy => (agy(&c.path).ok(), Vec::new()),
        Provider::Codex | Provider::OpenCode => recorded(&c.path).map_or_else(|_| Default::default(), |(stats, keys)| (Some(stats), keys)),
    };
    let threads = (agents.len() / PER_THREAD).clamp(1, THREADS);
    if threads == 1 {
        return agents.iter().map(read).collect();
    }
    // Threads of its own, not the sync's pool: a pool thread waiting on them would take up other sessions' loads
    // meanwhile and hold them all at once. Named for the thread that asked, so the sync's panic hook covers them.
    let name = format!("{}-children", std::thread::current().name().unwrap_or("ccm"));
    std::thread::scope(|scope| {
        let chunks: Vec<_> = agents
            .chunks(agents.len().div_ceil(threads))
            .map(|chunk| (chunk, std::thread::Builder::new().name(name.clone()).spawn_scoped(scope, move || chunk.iter().map(read).collect::<Vec<_>>())))
            .collect();
        // A chunk whose thread failed to spawn is read here instead.
        chunks
            .into_iter()
            .flat_map(|(chunk, h)| match h {
                Ok(h) => h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)),
                Err(_) => chunk.iter().map(read).collect(),
            })
            .collect()
    })
}

/// An Antigravity child's counts as `tree` has them, with the tokens its steps report.
fn agy(db: &std::path::Path) -> Result<Stats> {
    let (doc, loaded, steps) = Doc::from_reading(transcript::read(db)?);
    let mut s = stats::agy(&doc, &loaded);
    let f = facts::agy(&loaded, &doc, &steps);
    s.tokens = f.tokens;
    for t in f.turns.iter().filter_map(|t| t.tokens) {
        add_tokens(&mut s.tokens, t);
    }
    Ok(s)
}

/// The counts of a child whose CLI records them by turn, and its turns' content keys.
fn recorded(path: &std::path::Path) -> Result<(Stats, Vec<i64>)> {
    let (doc, r) = read_recorded(path)?;
    let facts = facts::recorded(&doc, &r);
    let keys = doc.turns.iter().zip(&facts.turns).filter_map(|(turn, of)| content_key(turn, &turn_text(turn), of)).collect();
    Ok((stats::recorded(&doc, &r), keys))
}

fn s(m: &Map<String, Value>, k: &str) -> Option<String> {
    m.get(k).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_string)
}

fn u(m: &Map<String, Value>, k: &str) -> Option<u64> {
    m.get(k).and_then(Value::as_u64)
}

fn child_row(c: &Child, stats: Option<Stats>, call_at: String, parent: Option<String>, workflow: Option<String>) -> ChildRow {
    let st = stats.as_ref();
    // A run's record times and counts every agent it ran, even one that left no transcript.
    let recorded = |k: &str| u(&c.meta, k).filter(|_| c.kind == DocKind::WorkflowAgent);
    ChildRow {
        child: c.short.clone(),
        kind: c.kind.as_str(),
        parent: parent.unwrap_or_default(),
        workflow: workflow.unwrap_or_default(),
        call_at,
        name: c.name.clone().or_else(|| c.description.clone()),
        role: c.role.clone(),
        model: c.model(st),
        state: c.state(st),
        turns: st.map(|s| s.turns),
        calls: st.map(|s| s.calls).or(recorded("toolCalls").map(|n| n as usize)),
        failed: st.map(|s| s.failed),
        tokens: st.map_or([None; 4], |s| s.tokens),
        duration_ms: recorded("durationMs").map(|ms| ms as i64).or(st.and_then(|s| s.duration_ms)),
    }
}

/// A run's row; one with no record takes its model, calls and tokens from its agents' transcripts' `totals`.
fn workflow_row(c: &Child, call_at: String, totals: Option<Totals>) -> WorkflowRow {
    let run: Map<String, Value> = std::fs::read(&c.path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let sections = workflow::sections(&run);
    let section = |name: &str| sections.iter().find(|x| x.name == name).map(|x| derive::head(&x.text, HEAD).to_string());
    let mut m = c.meta.clone();
    if let Some(t) = totals.filter(|_| s(&m, "status").as_deref() == Some(workflow::NO_RECORD)) {
        t.fill(&mut m);
        m.insert("defaultModel".to_string(), t.models.join(", ").into());
    }
    let m = &m;
    WorkflowRow {
        wf: c.short.clone(),
        call_at,
        name: c.name.clone(),
        status: s(m, "status"),
        summary: s(m, "summary"),
        model: s(m, "defaultModel"),
        phases: m.get("phases").and_then(Value::as_array).map_or(0, Vec::len),
        agents: u(m, "agentCount"),
        calls: u(m, "totalToolCalls"),
        tokens: u(m, "totalTokens"),
        duration_ms: u(m, "durationMs"),
        error: section("error"),
        result_head: section("result"),
    }
}

fn swarm_row(board: &Child) -> SwarmRow {
    let m = &board.meta;
    SwarmRow {
        swarm_id: s(m, "swarm_id"),
        title: s(m, "title"),
        goal: m.get("goal").and_then(|g| g.get("title")).and_then(Value::as_str).map(str::to_string),
        members: m.get("members").and_then(Value::as_array).map_or(0, Vec::len),
        posts: u(m, "posts").unwrap_or(0) as usize,
        inherited: board.inherited,
    }
}

fn board_rows(board: &Child) -> Vec<BoardRow> {
    static MENTION: OnceLock<Option<Regex>> = OnceLock::new();
    let mention = MENTION.get_or_init(|| Regex::new(r"(?:^|[^\w@])@([\w-]+)").ok()).as_ref();
    let mut posts = read_board(&board.path);
    posts.sort_by_key(|p| p.seq);
    posts
        .into_iter()
        .map(|p| {
            let mut names: Vec<&str> = Vec::new();
            for m in mention.into_iter().flat_map(|re| re.captures_iter(&p.text)).filter_map(|m| m.get(1)) {
                if !names.contains(&m.as_str()) {
                    names.push(m.as_str());
                }
            }
            BoardRow {
                seq: p.seq,
                ts: p.time.as_deref().and_then(local_time).map(iso),
                kind: if p.brief { "brief" } else { "post" },
                mentions: names.join(" "),
                agent: p.agent,
                text: p.text,
            }
        })
        .collect()
}

/// Store session `session`'s child rows.
pub fn write(conn: &Connection, session: i64, r: &ChildRows) -> Result<()> {
    let mut children = conn.prepare_cached("insert into s_children values (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?;
    for c in &r.children {
        let n = |v: Option<usize>| v.map(|v| v as i64);
        let tok = |i: usize| c.tokens[i].map(|t| t as i64);
        children.execute(params![
            session,
            c.child,
            c.kind,
            c.parent,
            c.workflow,
            c.call_at,
            c.name,
            c.role,
            c.model,
            c.state,
            n(c.turns),
            n(c.calls),
            n(c.failed),
            tok(0),
            tok(1),
            tok(2),
            tok(3),
            c.duration_ms,
        ])?;
    }
    let mut keys = conn.prepare_cached("insert into s_child_keys values (?,?)")?;
    for key in &r.keys {
        keys.execute(params![session, key])?;
    }
    let mut workflows = conn.prepare_cached("insert into s_workflows values (?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?;
    for w in &r.workflows {
        let n = |v: Option<u64>| v.map(|v| v as i64);
        workflows.execute(params![
            session,
            w.wf,
            w.call_at,
            w.name,
            w.status,
            w.summary,
            w.model,
            w.phases as i64,
            n(w.agents),
            n(w.calls),
            n(w.tokens),
            n(w.duration_ms),
            w.error,
            w.result_head,
        ])?;
    }
    let mut swarms = conn.prepare_cached("insert into s_swarms values (?,?,?,?,?,?,?)")?;
    for w in &r.swarms {
        swarms.execute(params![session, w.swarm_id, w.title, w.goal, w.members as i64, w.posts as i64, w.inherited])?;
    }
    let mut board = conn.prepare_cached("insert into s_board values (?,?,?,?,?,?,?)")?;
    for b in &r.board {
        board.execute(params![session, b.seq as i64, b.ts, b.kind, b.agent, b.mentions, b.text])?;
    }
    Ok(())
}
