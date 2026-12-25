//! Todos share a registry snapshot for display. Scope and claim changes also hold its writer lock.

mod blobs;
mod import;
mod model;
mod scope;
mod view;

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use chrono::Utc;
use uuid::Uuid;

use crate::registry::{ArchiveBlocker, Registry, RegistryStore};
use crate::store::{json_file, paths};
use blobs::Blobs;
use model::{tags, title, Data, Todo};
use view::Views;

pub use model::{Kind, Note};
pub use scope::{Scope, Target};
pub use view::{Attachment, Done, Gc, Imported, TodoView};

pub struct TodoStore {
    dir: PathBuf,
}

pub struct NewTodo<'a> {
    pub title: &'a str,
    pub kind: Kind,
    pub body: Option<String>,
    pub tags: &'a [String],
    pub after: &'a [String],
    pub attachments: &'a [PathBuf],
    pub claim: bool,
    pub target: Target<'a>,
}

#[derive(Default)]
pub struct Query<'a> {
    pub scope: Scope<'a>,
    pub kind: Option<Kind>,
    pub tags: &'a [String],
    pub text: Option<&'a str>,
    pub wip: bool,
    pub blocked: bool,
    pub ready: bool,
}

pub enum Change<'a> {
    Edit {
        title: Option<&'a str>,
        body: Option<&'a str>,
        kind: Option<Kind>,
        add: &'a [String],
        remove: &'a [String],
    },
    Move(Target<'a>),
    Note(&'a str),
    Block(&'a [String]),
    Unblock(&'a str),
    Claim {
        workspace: Option<&'a str>,
        force: bool,
    },
    Unclaim,
    Attach(&'a [PathBuf]),
    Detach(&'a str),
}

enum Locks {
    Both,
    Todos,
}

impl TodoStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn load(&self) -> Result<Data> {
        let path = paths::todos_json(&self.dir);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Ok(Data {
                    version: 1,
                    items: vec![],
                })
            }
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let data: Data = serde_json::from_slice(&bytes)
            .with_context(|| format!("parsing {}", path.display()))?;
        data.validate()
            .with_context(|| format!("invalid {}", path.display()))?;
        Ok(data)
    }

    /// Runs `commit` under the todo lock when workspace `id` has no open todos, else returns them. The caller already
    /// holds the registry lock, which always comes first.
    pub(crate) fn without_open_todos(
        &self,
        id: Uuid,
        commit: impl FnOnce() -> Result<()>,
    ) -> Result<Vec<ArchiveBlocker>> {
        json_file::locked(&paths::todos_json(&self.dir), || {
            let blockers: Vec<_> = self
                .load()?
                .items
                .into_iter()
                .filter(|t| t.workspace == Some(id))
                .map(|t| ArchiveBlocker {
                    id: t.id,
                    title: t.title,
                })
                .collect();
            if blockers.is_empty() {
                commit()?;
            }
            Ok(blockers)
        })
    }

    fn update<T>(
        &self,
        locks: Locks,
        change: impl FnOnce(&Registry, &mut Data, &mut Blobs) -> Result<T>,
    ) -> Result<(T, Vec<String>)> {
        let path = paths::todos_json(&self.dir);
        let write = || {
            json_file::locked(&path, || {
                let reg = RegistryStore::new(&self.dir).load()?;
                let mut data = self.load()?;
                let mut blobs = Blobs::new(paths::todo_attachments_dir(&self.dir));
                let result = change(&reg, &mut data, &mut blobs)?;
                data.validate()?;
                json_file::save(&path, &data)?;
                let deleted = blobs
                    .committed(&data)
                    .context("todos saved but attachment cleanup failed")?;
                Ok((result, deleted))
            })
        };
        match locks {
            Locks::Both => json_file::locked(&paths::registry_json(&self.dir), write),
            Locks::Todos => write(),
        }
    }

    pub fn show(&self, reference: &str) -> Result<TodoView> {
        let reg = RegistryStore::new(&self.dir).load()?;
        let data = self.load()?;
        let dir = paths::todo_attachments_dir(&self.dir);
        Ok(Views::new(&reg, &dir, &data).get(&data.items[data.resolve(reference)?]))
    }

    pub fn list(&self, cwd: &Path, query: Query<'_>) -> Result<Vec<TodoView>> {
        let reg = RegistryStore::new(&self.dir).load()?;
        let data = self.load()?;
        let selection = query.scope.select(&reg, cwd)?;
        let tags = tags(query.tags)?;
        let text = query.text.map(str::to_lowercase);
        let dir = paths::todo_attachments_dir(&self.dir);
        let views = Views::new(&reg, &dir, &data);
        let mut result: Vec<_> = data
            .items
            .iter()
            .filter(|t| {
                selection.matches(t)
                    && query.kind.is_none_or(|k| k == t.kind)
                    && tags.iter().all(|tag| t.tags.contains(tag))
                    && text.as_ref().is_none_or(|s| t.matches(s))
            })
            .map(|t| views.get(t))
            .filter(|v| {
                (!query.wip || v.claim_state == Some("wip"))
                    && (!query.blocked || v.state == "blocked")
                    && (!query.ready || matches!(v.state, "ready" | "stale"))
            })
            .collect();
        result.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
        Ok(result)
    }

    pub fn add(&self, cwd: &Path, new: NewTodo<'_>) -> Result<TodoView> {
        let (view, _) = self.update(Locks::Both, |reg, data, blobs| {
            let (space, repo, workspace) = new.target.resolve(reg, cwd)?;
            let mut item = Todo {
                id: data.mint()?,
                space,
                repo,
                workspace,
                kind: new.kind,
                title: title(new.title)?,
                body: new.body,
                tags: tags(new.tags)?,
                blocked_by: data.blockers(new.after)?,
                claimed_by: new
                    .claim
                    .then(|| scope::workspace(reg, cwd, None))
                    .transpose()?,
                notes: vec![],
                attachments: vec![],
                created_at: Utc::now(),
            };
            blobs.attach(&mut item.attachments, new.attachments)?;
            let i = data.items.len();
            data.items.push(item);
            Ok(Views::new(reg, &blobs.dir, data).get(&data.items[i]))
        })?;
        Ok(view)
    }

    pub fn change(&self, cwd: &Path, reference: &str, change: Change<'_>) -> Result<TodoView> {
        let locks = match change {
            Change::Move(_) | Change::Claim { .. } => Locks::Both,
            _ => Locks::Todos,
        };
        let (view, _) = self.update(locks, |reg, data, blobs| {
            let i = data.resolve(reference)?;
            match change {
                Change::Edit {
                    title: name,
                    body,
                    kind,
                    add,
                    remove,
                } => {
                    ensure!(
                        name.is_some()
                            || body.is_some()
                            || kind.is_some()
                            || !add.is_empty()
                            || !remove.is_empty(),
                        "specify at least one edit flag"
                    );
                    let t = &mut data.items[i];
                    if let Some(s) = name {
                        t.title = title(s)?;
                    }
                    if let Some(s) = body {
                        t.body = (!s.is_empty()).then(|| s.to_owned());
                    }
                    if let Some(k) = kind {
                        t.kind = k;
                    }
                    t.tags.extend_from_slice(add);
                    t.tags = tags(&t.tags)?;
                    let remove = tags(remove)?;
                    t.tags.retain(|s| !remove.contains(s));
                }
                Change::Move(target) => {
                    let t = &mut data.items[i];
                    (t.space, t.repo, t.workspace) = target.resolve(reg, cwd)?;
                }
                Change::Note(text) => data.items[i].notes.push(Note {
                    at: Utc::now(),
                    text: text.trim().into(),
                }),
                Change::Block(refs) => {
                    for id in data.blockers(refs)? {
                        let blockers = &mut data.items[i].blocked_by;
                        if !blockers.contains(&id) {
                            blockers.push(id);
                        }
                    }
                }
                Change::Unblock(r) => {
                    let key = model::reference(r)?;
                    let id = if data.items[i].blocked_by.contains(&key) {
                        key
                    } else {
                        data.items[data.resolve(r)?].id.clone()
                    };
                    let blockers = &mut data.items[i].blocked_by;
                    ensure!(
                        blockers.contains(&id),
                        "{id} is not a blocker of {reference}"
                    );
                    blockers.retain(|b| *b != id);
                }
                Change::Claim { workspace, force } => {
                    let id = scope::workspace(reg, cwd, workspace)?;
                    let task = &mut data.items[i];
                    ensure!(
                        task.claimed_by == Some(id)
                            || task.claim_state(reg) != Some("wip")
                            || force,
                        "already claimed by another workspace, use --force to take over"
                    );
                    task.claimed_by = Some(id);
                }
                Change::Unclaim => data.items[i].claimed_by = None,
                Change::Attach(files) => blobs.attach(&mut data.items[i].attachments, files)?,
                Change::Detach(blob) => blobs.detach(&mut data.items[i].attachments, blob)?,
            }
            Ok(Views::new(reg, &blobs.dir, data).get(&data.items[i]))
        })?;
        Ok(view)
    }

    pub fn done(&self, reference: &str) -> Result<Done> {
        let ((removed, unblocked), deleted_attachments) =
            self.update(Locks::Todos, |reg, data, blobs| {
                let i = data.resolve(reference)?;
                let removed = Views::new(reg, &blobs.dir, data).get(&data.items[i]);
                blobs.removed = data.items.remove(i).attachments;
                let mut affected = vec![];
                for (i, t) in data.items.iter_mut().enumerate() {
                    if t.blocked_by.contains(&removed.id) {
                        t.blocked_by.retain(|b| *b != removed.id);
                        affected.push(i);
                    }
                }
                let views = Views::new(reg, &blobs.dir, data);
                let unblocked = affected
                    .into_iter()
                    .map(|i| views.get(&data.items[i]))
                    .filter(|t| t.unmet_blockers.is_empty())
                    .collect();
                Ok((removed, unblocked))
            })?;
        Ok(Done {
            removed,
            unblocked,
            deleted_attachments,
        })
    }

    pub fn gc(&self) -> Result<Gc> {
        let (mut result, deleted) = self.update(Locks::Both, |reg, data, blobs| {
            let mut result = Gc::default();
            let open: HashSet<_> = data.items.iter().map(|t| t.id.clone()).collect();
            for t in &mut data.items {
                if t.claim_state(reg) == Some("stale") {
                    t.claimed_by = None;
                    result.cleared_claims.push(t.id.clone());
                }
                t.blocked_by.retain(|b| {
                    if open.contains(b) {
                        return true;
                    }
                    result.dropped_blockers.push(b.clone());
                    false
                });
            }
            blobs.sweep = true;
            Ok(result)
        })?;
        result.deleted_attachments = deleted;
        Ok(result)
    }
}

#[cfg(test)]
mod tests;
