//! A session's child as a document: a workflow run or swarm board through its own reader, a conversation through the
//! normal Claude Code or Antigravity reader, each with its [`Origin`] filled in from the family.

use std::path::Path;

use anyhow::{bail, Result};

use super::family::{links, spawn_at, Child, Family};
use super::{board, workflow, Doc, DocKind, Origin};
use crate::store;

impl Family {
    /// `child` read as a document. With the parent's document at hand, its origin names the call that spawned it.
    pub fn open_child(&self, child: &Child, parent: Option<&Doc>) -> Result<Doc> {
        let addr = self.addr(child);
        let mut doc = match child.kind {
            DocKind::Workflow => workflow::open(&child.path)?,
            DocKind::SwarmBoard => board::open(&child.path)?,
            _ => Doc::open(self.transcript(child)?)?,
        };
        let spawn = parent.and_then(|p| self.spawn_in(child, p));
        let meta = match child.kind {
            DocKind::Workflow | DocKind::SwarmBoard => std::mem::take(&mut doc.origin.meta),
            _ => child.meta.clone(),
        };
        let sections = std::mem::take(&mut doc.origin.sections);
        doc.origin = Origin { kind: child.kind, addr, parent: Some(self.parent.clone()), spawn, meta, sections, ..Origin::default() };
        let label = child.description.as_deref().filter(|_| child.framed());
        if let Some(title) = label.or_else(|| untitled(&doc.title).then(|| child.title_fallback()).flatten()) {
            doc.title = title.to_string();
        }
        Ok(doc)
    }

    /// A conversation child's transcript, or why it has none on disk.
    pub fn transcript<'a>(&self, child: &'a Child) -> Result<&'a Path> {
        if store::exists(&child.path) {
            return Ok(&child.path);
        }
        let addr = self.addr(child);
        match &child.workflow {
            Some(run) => bail!("{addr} has no transcript on disk: its workflow {run}'s run record has its prompt and result previews"),
            None => bail!("{addr} has no transcript on disk at {}", child.path.display()),
        }
    }

    /// `#n.k` of the call in `spawner` that started `child`, or `#n` of the turn that launched a forked skill.
    pub fn spawn_in(&self, child: &Child, spawner: &Doc) -> Option<String> {
        let (turn, k) = *links(spawner, self).get(&child.id)?;
        Some(spawn_at(spawner.turns[turn].n, k))
    }

    /// The document `child` was started from: the transcript of its parent agent, or the session's; `None` for a
    /// workflow's agent, which its run started, and for a swarm's board.
    pub fn spawner(&self, child: &Child) -> Option<Doc> {
        if matches!(child.kind, DocKind::WorkflowAgent | DocKind::SwarmBoard) {
            return None;
        }
        match child.parent_agent.as_deref().and_then(|id| self.get(id)) {
            Some(agent) => self.open_child(agent, None).ok(),
            None => Doc::open(&self.path).ok(),
        }
    }
}

fn untitled(title: &str) -> bool {
    let t = title.trim();
    t.is_empty() || t == "(untitled)"
}

#[cfg(test)]
mod tests;
