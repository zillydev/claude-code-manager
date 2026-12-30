use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use super::model::{Actor, Claim, Data, Note, Todo};
use crate::registry::Registry;

#[derive(Debug, Serialize)]
pub struct Attachment {
    pub name: String,
    pub display_name: String,
    pub path: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct TodoView {
    pub id: String,
    pub parent: Option<String>,
    pub children: Vec<String>,
    pub space: String,
    pub repo: Option<Uuid>,
    pub workspace: Option<Uuid>,
    pub workspace_name: Option<String>,
    pub repo_name: Option<String>,
    pub updated_at: DateTime<Utc>,
    pub updated_by: Option<Actor>,
    pub revision: Uuid,
    pub done_at: Option<DateTime<Utc>>,
    pub done_by: Option<Actor>,
    pub completion: Option<Uuid>,
    pub state: &'static str,
    pub title: String,
    pub body: Option<String>,
    pub tags: Vec<String>,
    pub blocked_by: Vec<String>,
    pub unmet_blockers: Vec<String>,
    pub blocks: Vec<String>,
    pub claimed_by: Option<Claim>,
    pub claimed_by_name: Option<String>,
    pub claim_state: Option<&'static str>,
    pub notes: Vec<Note>,
    pub attachments: Vec<Attachment>,
    pub created_at: DateTime<Utc>,
}

impl Todo {
    pub fn claim_state(&self, reg: &Registry) -> Option<&'static str> {
        self.claimed_by.as_ref().map(|c| {
            if self.eligible(reg, c) {
                "wip"
            } else {
                "stale"
            }
        })
    }
    pub fn matches(&self, needle: &str) -> bool {
        let text = [Some(&self.id), Some(&self.title), self.body.as_ref()];
        text.into_iter()
            .flatten()
            .chain(&self.tags)
            .chain(self.attachments.iter().map(|a| &a.display_name))
            .chain(self.notes.iter().map(|n| &n.text))
            .any(|s| s.to_lowercase().contains(needle))
    }
}

pub(super) struct Views<'a> {
    reg: &'a Registry,
    dir: &'a Path,
    open: HashSet<&'a str>,
    children: HashMap<&'a str, Vec<String>>,
    dependents: HashMap<&'a str, Vec<String>>,
}

impl<'a> Views<'a> {
    pub fn new(reg: &'a Registry, dir: &'a Path, data: &'a Data) -> Self {
        let mut dependents: HashMap<&str, Vec<String>> =
            data.items.iter().map(|t| (t.id.as_str(), vec![])).collect();
        let mut children: HashMap<&str, Vec<String>> = HashMap::new();
        for t in &data.items {
            if let Some(id) = &t.parent {
                children.entry(id).or_default().push(t.id.clone());
            }
            for b in &t.blocked_by {
                if let Some(edges) = dependents.get_mut(b.as_str()) {
                    edges.push(t.id.clone());
                }
            }
        }
        Self {
            reg,
            dir,
            open: data
                .items
                .iter()
                .filter(|t| t.done_at.is_none())
                .map(|t| t.id.as_str())
                .collect(),
            children,
            dependents,
        }
    }

    pub fn get(&self, t: &Todo) -> TodoView {
        let name = |id: Uuid| self.reg.workspaces.get(&id).map(|p| p.name.clone());
        let claim_state = t.claim_state(self.reg);
        let unmet_blockers: Vec<_> = t
            .blocked_by
            .iter()
            .filter(|b| self.open.contains(b.as_str()))
            .cloned()
            .collect();
        let state = if t.done_at.is_some() {
            "done"
        } else if unmet_blockers.is_empty() {
            claim_state.unwrap_or("ready")
        } else {
            "blocked"
        };
        TodoView {
            id: t.id.clone(),
            parent: t.parent.clone(),
            children: self
                .children
                .get(t.id.as_str())
                .cloned()
                .unwrap_or_default(),
            space: t.space.clone(),
            repo: t.repo,
            workspace: t.workspace,
            repo_name: t
                .repo
                .and_then(|id| self.reg.repos.get(&id).map(|r| r.name.clone())),
            workspace_name: t.workspace.and_then(name),
            updated_at: t.updated_at,
            updated_by: t.updated_by.clone(),
            revision: t.revision,
            done_at: t.done_at,
            done_by: t.done_by.clone(),
            completion: t.completion,
            state,
            title: t.title.clone(),
            body: t.body.clone(),
            tags: t.tags.clone(),
            blocked_by: t.blocked_by.clone(),
            unmet_blockers,
            blocks: self.dependents[t.id.as_str()].clone(),
            claimed_by: t.claimed_by.clone(),
            claimed_by_name: t.claimed_by.as_ref().and_then(|c| name(c.workspace)),
            claim_state,
            notes: t.notes.clone(),
            attachments: t
                .attachments
                .iter()
                .map(|n| Attachment {
                    name: n.name.clone(),
                    display_name: n.display_name.clone(),
                    path: self.dir.join(&n.name),
                })
                .collect(),
            created_at: t.created_at,
        }
    }
}

#[derive(Serialize, Default)]
pub struct Gc {
    pub cleared_claims: Vec<String>,
    pub dropped_blockers: Vec<String>,
    pub deleted_attachments: Vec<String>,
}

#[derive(Serialize)]
pub struct Imported {
    pub added: Vec<TodoView>,
    pub skipped: usize,
    pub remapped_edges: usize,
    pub noted_legacy_claims: usize,
}
