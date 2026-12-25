use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use super::model::{Data, Kind, Note, Todo};
use crate::registry::Registry;

#[derive(Debug, Serialize)]
pub struct Attachment {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct TodoView {
    pub id: String,
    pub space: String,
    pub repo: Option<Uuid>,
    pub workspace: Option<Uuid>,
    pub workspace_name: Option<String>,
    pub repo_name: Option<String>,
    pub kind: Kind,
    pub state: &'static str,
    pub title: String,
    pub body: Option<String>,
    pub tags: Vec<String>,
    pub blocked_by: Vec<String>,
    pub unmet_blockers: Vec<String>,
    pub blocks: Vec<String>,
    pub claimed_by: Option<Uuid>,
    pub claimed_by_name: Option<String>,
    pub claim_state: Option<&'static str>,
    pub notes: Vec<Note>,
    pub attachments: Vec<Attachment>,
    pub created_at: DateTime<Utc>,
}

impl Todo {
    pub fn claim_state(&self, reg: &Registry) -> Option<&'static str> {
        self.claimed_by.map(|id| {
            if reg
                .workspaces
                .get(&id)
                .is_some_and(|p| p.archived_at.is_none())
            {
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
            .chain(self.notes.iter().map(|n| &n.text))
            .any(|s| s.to_lowercase().contains(needle))
    }
}

pub(super) struct Views<'a> {
    reg: &'a Registry,
    dir: &'a Path,
    dependents: HashMap<&'a str, Vec<String>>,
}

impl<'a> Views<'a> {
    pub fn new(reg: &'a Registry, dir: &'a Path, data: &'a Data) -> Self {
        let mut dependents: HashMap<&str, Vec<String>> =
            data.items.iter().map(|t| (t.id.as_str(), vec![])).collect();
        for t in &data.items {
            for b in &t.blocked_by {
                if let Some(edges) = dependents.get_mut(b.as_str()) {
                    edges.push(t.id.clone());
                }
            }
        }
        Self {
            reg,
            dir,
            dependents,
        }
    }

    pub fn get(&self, t: &Todo) -> TodoView {
        let name = |id: Uuid| self.reg.workspaces.get(&id).map(|p| p.name.clone());
        let claim_state = t.claim_state(self.reg);
        let unmet_blockers: Vec<_> = t
            .blocked_by
            .iter()
            .filter(|b| self.dependents.contains_key(b.as_str()))
            .cloned()
            .collect();
        let state = if unmet_blockers.is_empty() {
            claim_state.unwrap_or("ready")
        } else {
            "blocked"
        };
        TodoView {
            id: t.id.clone(),
            space: t.space.clone(),
            repo: t.repo,
            workspace: t.workspace,
            repo_name: t
                .repo
                .and_then(|id| self.reg.repos.get(&id).map(|r| r.name.clone())),
            workspace_name: t.workspace.and_then(name),
            kind: t.kind,
            state,
            title: t.title.clone(),
            body: t.body.clone(),
            tags: t.tags.clone(),
            blocked_by: t.blocked_by.clone(),
            unmet_blockers,
            blocks: self.dependents[t.id.as_str()].clone(),
            claimed_by: t.claimed_by,
            claimed_by_name: t.claimed_by.and_then(name),
            claim_state,
            notes: t.notes.clone(),
            attachments: t
                .attachments
                .iter()
                .map(|n| Attachment {
                    name: n.clone(),
                    path: self.dir.join(n),
                })
                .collect(),
            created_at: t.created_at,
        }
    }
}

#[derive(Serialize)]
pub struct Done {
    pub removed: TodoView,
    pub unblocked: Vec<TodoView>,
    pub deleted_attachments: Vec<String>,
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
