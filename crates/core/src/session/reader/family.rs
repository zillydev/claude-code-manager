//! The documents read beside a top-level session, from one walk of what its CLI stored of them: which children there are,
//! how each is addressed (`<parent>/<child>`), and which call spawned each.

mod agy;
mod claude;
mod codex;
mod links;
mod opencode;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{bail, Result};
use serde_json::{Map, Value};

pub(super) use claude::agent_ids;
pub use links::{links, spawn_at};
pub(super) use links::FORKED_SKILL;

use super::about::short;
use super::{Doc, DocKind};
use crate::store::Provider;

/// One document beside a session.
#[derive(Debug, Clone, PartialEq)]
pub struct Child {
    /// The agentId, workflow run id (`wf_c9ba42b7-7fd`), Agy conversation uuid, or `board`.
    pub id: String,
    /// The handle unique within the family that a scoped address uses: a roster or teammate name, `board`, or the
    /// shortest unique prefix of the id (8 characters, `wf_` and 8 for a workflow).
    pub short: String,
    pub kind: DocKind,
    /// A teammate's, roster member's or subagent's `name`, or a workflow's `workflowName`.
    pub name: Option<String>,
    pub description: Option<String>,
    /// A Claude agent's type, or an Agy manifest's role.
    pub role: Option<String>,
    /// Its transcript, run record or board; a workflow agent known only from its run record has none on disk.
    pub path: PathBuf,
    /// The Claude agent that spawned this one (`parentAgentId`).
    pub parent_agent: Option<String>,
    /// A workflow agent's run id.
    pub workflow: Option<String>,
    /// The spawning call's id, when the child's meta records one.
    pub tool_use_id: Option<String>,
    /// The kind's metadata, as `info --json` prints it.
    pub meta: Map<String, Value>,
    /// A swarm worker or board a fork copied: the session that runs the swarm owns them.
    pub inherited: bool,
}

impl Child {
    pub(super) fn new(id: String, kind: DocKind, path: PathBuf) -> Child {
        Child {
            id,
            short: String::new(),
            kind,
            name: None,
            description: None,
            role: None,
            path,
            parent_agent: None,
            workflow: None,
            tool_use_id: None,
            meta: Map::new(),
            inherited: false,
        }
    }

    /// Whether its first prompt is a harness's frame rather than a task (a workflow agent, a fork), so its label or
    /// description says better what it did.
    pub fn framed(&self) -> bool {
        self.kind == DocKind::WorkflowAgent || self.meta.get("isFork").and_then(Value::as_bool) == Some(true) || self.role.as_deref() == Some("fork")
    }

    /// What a child whose transcript has no prompt is called: its name, then its role, then its description.
    pub fn title_fallback(&self) -> Option<&str> {
        [&self.name, &self.role, &self.description].into_iter().flatten().map(String::as_str).find(|s| !s.trim().is_empty())
    }

    /// Whether its short handle is the id cut to a prefix, lengthened on a collision, rather than a name. A Codex
    /// agent is handled by its task name, as Codex addresses it.
    fn short_is_prefix(&self) -> bool {
        match self.kind {
            DocKind::Teammate | DocKind::SwarmBoard => false,
            DocKind::SwarmWorker => self.name.is_none(),
            DocKind::Subagent if self.is_codex() => self.name.is_none(),
            _ => true,
        }
    }

    /// A Codex agent named by its task, whose handle is scoped under its spawner's (`child/grand`).
    fn is_codex(&self) -> bool {
        self.kind == DocKind::Subagent && self.name.is_some() && Provider::from_path(&self.path) == Provider::Codex
    }
}

/// How many children of each kind a session has, leaving out what a fork inherited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Counts {
    pub subagents: usize,
    pub teammates: usize,
    pub workflows: usize,
    pub workflow_agents: usize,
    pub swarm_workers: usize,
    pub board_posts: usize,
}

impl Counts {
    pub fn of<'a>(children: impl IntoIterator<Item = &'a Child>) -> Counts {
        let mut c = Counts::default();
        for child in children.into_iter().filter(|c| !c.inherited) {
            match child.kind {
                DocKind::Subagent => c.subagents += 1,
                DocKind::Teammate => c.teammates += 1,
                DocKind::Workflow => c.workflows += 1,
                DocKind::WorkflowAgent => c.workflow_agents += 1,
                DocKind::SwarmWorker => c.swarm_workers += 1,
                DocKind::SwarmBoard => c.board_posts += child.meta.get("posts").and_then(Value::as_u64).unwrap_or(0) as usize,
                DocKind::Session => {}
            }
        }
        c
    }

    /// Every child that is a conversation: subagents, teammates, workflow agents and swarm workers.
    pub fn agents(&self) -> usize {
        self.subagents + self.teammates + self.workflow_agents + self.swarm_workers
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Family {
    /// The parent session's id.
    pub parent: String,
    /// The parent's transcript.
    pub path: PathBuf,
    provider: Provider,
    /// [`Family::short`], once asked for.
    short: OnceLock<String>,
    pub children: Vec<Child>,
    /// The session that runs the swarm this one's `brain/` holds a copy of.
    pub inherited_from: Option<String>,
}

impl Family {
    pub fn of(doc: &Doc) -> Family {
        Family::at(&doc.path, doc.provider, &doc.session_id)
    }

    /// The children of the session `id` whose file is `path`.
    pub fn at(path: &Path, provider: Provider, id: &str) -> Family {
        let mut family = Family { parent: id.to_string(), path: path.to_path_buf(), provider, ..Family::default() };
        match provider {
            Provider::Claude => claude::walk(path, &mut family.children),
            Provider::Agy => family.inherited_from = agy::walk(path, id, &mut family.children),
            Provider::Codex => codex::walk(path, id, &mut family.children),
            Provider::OpenCode => opencode::walk(path, &mut family.children),
        }
        assign_shorts(&mut family.children);
        family
    }

    /// The parent's handle in scoped addresses: its [`short`] id, or a Codex or OpenCode session's shortest unique prefix.
    /// Finding that one reads every session's id, which a sync of them all must not do for each.
    pub fn short(&self) -> &str {
        self.short.get_or_init(|| match self.provider {
            // Codex ids made within a minute share 8 characters: the handle runs to where the root's sessions differ.
            Provider::Codex => codex::session_short(&self.path, &self.parent),
            Provider::OpenCode => opencode::session_short(&self.path, &self.parent),
            _ => short(&self.parent),
        })
    }

    /// Every file the family of the session at `path` is read from, sorted: a signature over their sizes and times
    /// changes when a child is added or written to. None for OpenCode, whose sessions share one database.
    pub fn sources(path: &Path, provider: Provider) -> Vec<PathBuf> {
        let mut out = Vec::new();
        match provider {
            Provider::Claude => claude::sources(path, &mut out),
            Provider::Agy => agy::sources(path, &mut out),
            Provider::Codex => {
                let id = crate::store::paths::session_id(path).unwrap_or_default();
                codex::sources(path, &id, &mut out)
            }
            Provider::OpenCode => {}
        }
        out.sort();
        out
    }

    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }

    pub fn counts(&self) -> Counts {
        Counts::of(&self.children)
    }

    /// The child's scoped address: `<parent>/<child>`.
    pub fn addr(&self, child: &Child) -> String {
        format!("{}/{}", self.short(), child.short)
    }

    /// The child `id` names. An agentId a workflow agent shares with a subagent names the subagent: that is the one
    /// calls and `parentAgentId`s point at.
    pub fn get(&self, id: &str) -> Option<&Child> {
        self.children.iter().filter(|c| c.id == id).min_by_key(|c| c.kind == DocKind::WorkflowAgent)
    }

    /// The agent `id` of the workflow run `run`.
    pub fn agent_of(&self, run: &str, id: &str) -> Option<&Child> {
        self.children.iter().find(|c| c.workflow.as_deref() == Some(run) && c.id == id)
    }

    /// The child `sel` names: its short handle exactly, else its id or name exactly, else a unique prefix (4 or more
    /// characters) of its id or handle. Case is ignored.
    pub fn select(&self, sel: &str) -> Result<&Child> {
        self.select_in(None, sel)
    }

    /// [`Family::select`] among the children `scope` started (`<sid>/<agent>/<child>`, `<sid>/<run>/<agent>`), or
    /// among all of them.
    pub fn select_in(&self, scope: Option<&Child>, sel: &str) -> Result<&Child> {
        let sel = sel.trim();
        let pool: Vec<&Child> = match scope {
            Some(s) => self.children.iter().filter(|c| c.parent_agent.as_deref() == Some(&s.id) || c.workflow.as_deref() == Some(&s.id)).collect(),
            None => self.children.iter().collect(),
        };
        // A twin's handle carries its run (`wf_…/a…`); inside the run its last part names it.
        let handle = |c: &Child| if scope.is_some() { c.short.rsplit('/').next().unwrap_or_default().to_string() } else { c.short.clone() };
        let eq = |s: &str| s.eq_ignore_ascii_case(sel);
        let p = sel.to_ascii_lowercase();
        let starts = |s: &str| s.to_ascii_lowercase().starts_with(&p);
        let tiers: [&dyn Fn(&Child) -> bool; 3] = [
            &|c| eq(&handle(c)),
            &|c| eq(&c.id) || c.name.as_deref().is_some_and(eq),
            &|c| sel.chars().count() >= 4 && (starts(&c.id) || starts(&handle(c))),
        ];
        let found = tiers.iter().map(|t| pool.iter().copied().filter(|c| t(c)).collect::<Vec<_>>()).find(|f| !f.is_empty()).unwrap_or_default();
        match found.as_slice() {
            [one] => Ok(one),
            [] => match scope {
                Some(s) => bail!("no child '{sel}' under {}", self.addr(s)),
                None => bail!("{}", self.missing(sel)),
            },
            many => {
                let addrs: Vec<String> = many.iter().map(|c| format!("{} ({})", self.addr(c), c.kind.as_str())).collect();
                bail!("'{sel}' matches {} children of {}: {}", many.len(), self.short(), addrs.join(", "))
            }
        }
    }

    fn missing(&self, sel: &str) -> String {
        const LIST: usize = 12;
        if self.children.is_empty() {
            return format!("no child '{sel}': {} has no subagents, teammates, workflows or swarm", self.short());
        }
        // Workflow agents last: there can be hundreds, and their workflow lists them. A fork's copied workers are
        // its owner's.
        let mut handles: Vec<&Child> = self.children.iter().filter(|c| !(c.inherited && c.kind == DocKind::SwarmWorker)).collect();
        handles.sort_by_key(|c| c.kind == DocKind::WorkflowAgent);
        let shown: Vec<&str> = handles.iter().take(LIST).map(|c| c.short.as_str()).collect();
        let more = handles.len().saturating_sub(LIST);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        format!("no child '{sel}' in {}; its children: {}{more}", self.short(), shown.join(", "))
    }
}

/// Gives every child a handle no other child has. A name shared by two children takes `~` and the shortest prefix of
/// the id that tells them apart (`x~ateam-x-1`). A prefix-handled child whose agentId is not hex takes its name when
/// no other child has it; else it takes the shortest prefix of its id, from [`short`], that no other child's id or
/// handle starts with and that does not end in `-`; a workflow agent whose agentId another child also has is addressed
/// through its run (`wf_c9ba42b7/a857d7d8`).
fn assign_shorts(children: &mut [Child]) {
    let lower: Vec<String> = children.iter().map(|c| c.id.to_ascii_lowercase()).collect();
    for c in children.iter_mut().filter(|c| !c.short_is_prefix() && c.short.is_empty()) {
        c.short = c.name.clone().unwrap_or_else(|| c.id.clone());
    }
    let named: Vec<String> = children.iter().map(|c| if c.short_is_prefix() { String::new() } else { c.short.to_ascii_lowercase() }).collect();
    // A Codex agent's name need only differ from its siblings': its handle sits under its spawner's.
    let codex: Vec<bool> = children.iter().map(Child::is_codex).collect();
    let spawner: Vec<Option<String>> = children.iter().map(|c| c.parent_agent.clone()).collect();
    let siblings = |i: usize, j: usize| !codex[i] || (codex[j] && spawner[i] == spawner[j]);
    for i in 0..children.len() {
        let twins: Vec<usize> = (0..children.len()).filter(|&j| j != i && !named[i].is_empty() && named[j] == named[i] && siblings(i, j)).collect();
        if !twins.is_empty() {
            let unique = |p: &str| twins.iter().all(|&j| !lower[j].starts_with(p));
            let id = &children[i].id;
            let len = (4..id.len()).find(|&n| lower[i].is_char_boundary(n) && unique(&lower[i][..n])).unwrap_or(id.len());
            children[i].short = format!("{}~{}", children[i].short, &id[..len]);
        }
    }
    let names: Vec<String> = children.iter().map(|c| c.short.to_ascii_lowercase()).collect();
    let given: Vec<Option<String>> = children.iter().map(|c| c.name.as_deref().map(str::to_ascii_lowercase)).collect();
    for i in 0..children.len() {
        if !children[i].short_is_prefix() {
            continue;
        }
        let id = &children[i].id;
        // An id that is not `a` and hex (`agent-aremind-me-what-ff22…`) names its agent; its own name says it best.
        let hex = id.strip_prefix('a').is_some_and(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()));
        let unique = |n: &String| (0..children.len()).all(|j| j == i || (given[j].as_ref() != Some(n) && names[j] != *n));
        if let Some(name) = given[i].as_ref().filter(|n| !hex && !id.starts_with("wf_") && unique(n)) {
            children[i].short = children[i].name.clone().unwrap_or_else(|| name.clone());
            continue;
        }
        let base = short(id).len();
        let taken = |p: &str| (0..children.len()).any(|j| j != i && lower[j] != lower[i] && (lower[j].starts_with(p) || names[j] == p));
        let clean = |n: usize| lower[i].is_char_boundary(n) && !lower[i][..n].ends_with('-') && !taken(&lower[i][..n]);
        let len = (base..id.len()).find(|&n| clean(n)).unwrap_or(id.len());
        children[i].short = id[..len].to_string();
    }
    let own: Vec<String> = children.iter().map(|c| c.short.clone()).collect();
    for i in (0..children.len()).filter(|&i| codex[i]) {
        let mut at = children[i].parent_agent.clone();
        // Bounded by the family's size, so a spawn loop in a hand-edited file ends.
        for _ in 0..children.len() {
            let Some(j) = at.as_deref().and_then(|p| children.iter().position(|c| c.id == p)) else { break };
            children[i].short = format!("{}/{}", own[j], children[i].short);
            at = children[j].parent_agent.clone();
        }
    }
    for i in 0..children.len() {
        let twin = (0..children.len()).any(|j| j != i && lower[j] == lower[i]);
        let Some(run) = children[i].workflow.clone().filter(|_| twin && children[i].kind == DocKind::WorkflowAgent) else { continue };
        let run_short = children.iter().find(|c| c.kind == DocKind::Workflow && c.id == run).map_or_else(|| run.clone(), |c| c.short.clone());
        children[i].short = format!("{run_short}/{}", children[i].short);
    }
}

/// `obj[k]` for each of `keys` it has, in that order.
pub(super) fn pick(obj: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    keys.iter().filter_map(|k| obj.get(*k).filter(|v| !v.is_null()).map(|v| (k.to_string(), v.clone()))).collect()
}

pub(super) fn str_of(obj: &Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

pub(super) fn read_json(path: &Path) -> Option<Map<String, Value>> {
    match serde_json::from_slice(&std::fs::read(path).ok()?).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
