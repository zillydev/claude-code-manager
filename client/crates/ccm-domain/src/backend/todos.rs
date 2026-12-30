//! Local backlog snapshots and conditional, connection-scoped writes.
use super::ProjectsDoc;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const MAX_ATTACHMENT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodosDoc {
    pub items: Vec<TodoItem>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoDoneBy {
    pub workspace: Option<String>,
    pub session: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoClaim {
    pub workspace: String,
    pub session: Option<String>,
    // Takeover compares the complete stored instant.
    pub at_ns: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoNote {
    pub author: Option<TodoDoneBy>,
    pub at_ms: i64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoAttachment {
    pub name: String,
    pub display_name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    pub id: String,
    pub parent: Option<String>,
    pub space: String,
    pub repo: Option<String>,
    pub workspace: Option<String>,
    pub workspace_name: Option<String>,
    pub repo_name: Option<String>,
    pub updated_at_ms: i64,
    pub updated_by: Option<TodoDoneBy>,
    pub revision: String,
    pub done_at_ms: Option<i64>,
    pub done_by: Option<TodoDoneBy>,
    pub completion: Option<String>,
    pub title: String,
    pub body: Option<String>,
    pub tags: Vec<String>,
    pub blocked_by: Vec<String>,
    pub unmet_blockers: Vec<String>,
    pub blocks: Vec<String>,
    pub claimed_by: Option<TodoClaim>,
    pub claimed_by_name: Option<String>,
    pub stale: bool,
    pub notes: Vec<TodoNote>,
    pub attachments: Vec<TodoAttachment>,
    pub created_at_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TodoScope {
    #[default]
    All,
    Space(String),
    Repo(String),
    Workspace(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoReceipt(pub String);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TodoCommand {
    Add {
        scope: TodoScope,
        parent: Option<String>,
        title: String,
        body: Option<String>,
        tags: Vec<String>,
        after: Vec<String>,
        claim: bool,
    },
    EditTitle {
        id: String,
        base: String,
        title: String,
    },
    EditBody {
        id: String,
        base: Option<String>,
        body: String,
    },
    SetTags {
        id: String,
        base: Vec<String>,
        tags: Vec<String>,
    },
    Note {
        id: String,
        text: String,
    },
    Block {
        id: String,
        after: Vec<String>,
    },
    Unblock {
        id: String,
        blocker: String,
    },
    Claim {
        id: String,
        base: Option<TodoClaim>,
        force: bool,
    },
    Release {
        id: String,
        base: TodoClaim,
    },
    Move {
        id: String,
        revision: String,
        scope: TodoScope,
    },
    Reparent {
        id: String,
        parent: Option<String>,
    },
    ArchiveMove {
        id: String,
        revision: String,
        workspace: String,
    },
    Done {
        id: String,
        revision: String,
    },
    Reopen {
        id: String,
        revision: String,
    },
    Undo(UndoReceipt),
    AttachBytes {
        id: String,
        name: String,
        bytes: Vec<u8>,
    },
    ReadAttachment {
        id: String,
        name: String,
    },
    Detach {
        id: String,
        name: String,
    },
    Rm {
        id: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TodoOutcome {
    Saved { id: String, receipt: Option<UndoReceipt>, skipped_claim: bool },
    Attachment { id: String, name: String, bytes: Vec<u8> },
    Conflict { current: Box<TodoItem> },
    UndoStale { id: String },
    Failed { error: String },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TodoFilter {
    pub scope: TodoScope,
    pub done: bool,
    pub tags: Vec<String>,
    pub search: String,
    pub since_ms: Option<i64>,
    pub until_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TodoGroup {
    Claimed,
    Project(String, Option<String>),
    Blocked,
    Done(std::cmp::Reverse<i64>),
}

impl TodoItem {
    fn linked<'a>(&self, projects: &'a ProjectsDoc) -> Option<&'a String> {
        let owner = projects.workspace(self.workspace.as_deref()?)?;
        owner.linked_repo.as_ref().filter(|_| owner.archived_at_ms.is_none() || self.done_at_ms.is_some())
    }

    pub fn in_scope(&self, scope: &TodoScope, projects: &ProjectsDoc) -> bool {
        match scope {
            TodoScope::All => true,
            TodoScope::Space(space) => space == &self.space,
            TodoScope::Repo(id) => self.repo.as_ref().or_else(|| self.linked(projects)) == Some(id),
            TodoScope::Workspace(id) => {
                self.workspace.as_ref() == Some(id)
                    || self.claimed_by.as_ref().is_some_and(|c| c.workspace == *id)
                    || self.done_by.as_ref().and_then(|a| a.workspace.as_ref()) == Some(id)
            }
        }
    }

    pub fn group(&self, projects: &ProjectsDoc, offset_min: i32) -> TodoGroup {
        if let Some(at) = self.done_at_ms {
            TodoGroup::Done(std::cmp::Reverse((at.saturating_add(i64::from(offset_min) * 60000)).div_euclid(86400000)))
        } else if !self.unmet_blockers.is_empty() {
            TodoGroup::Blocked
        } else if self.claimed_by.is_some() {
            TodoGroup::Claimed
        } else {
            TodoGroup::Project(self.space.clone(), self.repo.as_ref().or_else(|| self.linked(projects)).cloned())
        }
    }
}

impl TodosDoc {
    /// A move covers descendants even through finished ancestors absent from the selection.
    pub fn move_roots(&self, ids: &[String]) -> Vec<String> {
        let selected: HashSet<_> = ids.iter().collect();
        let parents: HashMap<_, _> = self.items.iter().filter_map(|t| Some((&t.id, t.parent.as_ref()?))).collect();
        ids.iter()
            .filter(|id| {
                let mut current = *id;
                while let Some(parent) = parents.get(current) {
                    if selected.contains(parent) {
                        return false;
                    }
                    current = parent;
                }
                true
            })
            .cloned()
            .collect()
    }

    pub fn filtered(&self, filter: &TodoFilter, projects: &ProjectsDoc, offset: impl Fn(i64) -> i32) -> Vec<&TodoItem> {
        let needle = filter.search.trim().to_lowercase();
        let mut rows: Vec<_> = self
            .items
            .iter()
            .filter(|item| {
                item.done_at_ms.is_some() == filter.done
                    && item.done_at_ms.is_none_or(|at| filter.since_ms.is_none_or(|v| at >= v) && filter.until_ms.is_none_or(|v| at < v))
                    && item.in_scope(&filter.scope, projects)
                    && filter.tags.iter().all(|t| item.tags.contains(t))
                    && (needle.is_empty()
                        || [&item.id, &item.title]
                            .into_iter()
                            .chain(&item.body)
                            .chain(&item.tags)
                            .chain(item.notes.iter().map(|n| &n.text))
                            .chain(item.attachments.iter().map(|a| &a.display_name))
                            .any(|s| s.to_lowercase().contains(&needle)))
            })
            .collect();
        rows.sort_by_cached_key(|item| {
            (
                item.group(projects, item.done_at_ms.map(&offset).unwrap_or_default()),
                std::cmp::Reverse(item.done_at_ms.unwrap_or(item.updated_at_ms)),
                &item.id,
            )
        });
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn workspace_union_is_distinct(scoped:bool, held:bool,done:bool) {
            let workspace=||"here".to_string();
            let row=TodoItem{workspace:scoped.then(workspace),claimed_by:(held && !done).then(||TodoClaim{workspace:workspace(),session:None,at_ns:42}),
                done_at_ms:done.then_some(42),done_by:(held && done).then(||TodoDoneBy{workspace:Some(workspace()),session:None}),
                ..Default::default()};
            let doc=TodosDoc{items:vec![row],error:None};
            let filter=TodoFilter{scope:TodoScope::Workspace(workspace()),done,..Default::default()};
            prop_assert_eq!(doc.filtered(&filter,&ProjectsDoc::default(),|_|0).len(),usize::from(scoped||held));
        }
    }

    #[test]
    fn filenames_tags_blockers_and_local_completion_dates() {
        let row = TodoItem {
            tags: vec!["bug".into()],
            attachments: vec![TodoAttachment { name: "hash".into(), display_name: "Proof.png".into() }],
            ..Default::default()
        };
        let blocked = TodoItem { unmet_blockers: vec!["abcdef".into()], ..row.clone() };
        let done = TodoItem { done_at_ms: Some(0), ..row.clone() };
        let projects = ProjectsDoc::default();
        assert_eq!(done.group(&projects, -1), TodoGroup::Done(std::cmp::Reverse(-1)));
        let doc = TodosDoc { items: vec![blocked, row, done], error: None };
        let filter = TodoFilter { search: "PROOF".into(), tags: vec!["bug".into()], ..Default::default() };
        assert_eq!(doc.filtered(&filter, &projects, |_| 0), vec![&doc.items[1], &doc.items[0]]);
    }
}
