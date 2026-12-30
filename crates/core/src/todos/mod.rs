//! Registry-dependent writes lock the registry before the todo document.

mod archive;
mod blobs;
mod change;
mod import;
mod migrate;
mod model;
mod scope;
mod tree;
mod view;

use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use anyhow::{ensure, Context, Result};
use chrono::Utc;
use uuid::Uuid;

use crate::registry::{Registry, RegistryStore};
use crate::store::{json_file, paths};
use blobs::Blobs;
use model::{tags, title, Data, Todo};
use view::Views;

pub use change::{Change, Conflict, Expected, Mutation, StaleUndo, UndoReceipt};
pub use migrate::Migration;
pub use model::{Actor, Claim, Note};
pub use scope::{Scope, Target};
pub use view::{Attachment, Gc, Imported, TodoView};

pub struct TodoStore {
    dir: PathBuf,
}

pub struct NewTodo<'a> {
    pub title: &'a str,
    pub body: Option<String>,
    pub tags: &'a [String],
    pub after: &'a [String],
    pub attachments: &'a [PathBuf],
    pub claim: bool,
    pub target: Option<Target>,
    pub parent: Option<String>,
    pub actor: Actor,
}

pub struct Query<'a> {
    pub scope: Scope,
    pub only: bool,
    pub done: bool,
    pub tags: &'a [String],
    pub text: Option<&'a str>,
    pub wip: bool,
    pub blocked: bool,
    pub ready: bool,
}

impl Query<'_> {
    pub fn new(scope: Scope) -> Self {
        Self {
            scope,
            only: false,
            done: false,
            tags: &[],
            text: None,
            wip: false,
            blocked: false,
            ready: false,
        }
    }
}

enum Locks {
    Both,
    Todos,
}

#[derive(serde::Deserialize)]
struct Version {
    version: u64,
}

fn decode(bytes: &[u8]) -> Result<Data> {
    let v = serde_json::from_slice::<Version>(bytes)?.version;
    ensure!(v != 1, "todos.json version 1 requires ccm todo migrate-v2");
    ensure!(v == 2, "unsupported todos.json version {v}");
    let data: Data = serde_json::from_slice(bytes)?;
    data.validate()?;
    Ok(data)
}

impl TodoStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn load(&self) -> Result<Data> {
        let path = paths::todos_json(&self.dir);
        match fs::read(&path) {
            Ok(bytes) => decode(&bytes).with_context(|| format!("invalid {}", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Data {
                version: 2,
                items: vec![],
            }),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    fn update<T>(
        &self,
        locks: Locks,
        change: impl FnOnce(&Registry, &mut Data, &mut Blobs) -> Result<T>,
    ) -> Result<(T, Vec<String>)> {
        let path = paths::todos_json(&self.dir);
        let write = || {
            let reg = RegistryStore::new(&self.dir).load()?;
            let mut data = self.load()?;
            self.reconcile(&reg, &mut data)?;
            let original = data.items.clone();
            let mut blobs = Blobs::new(paths::todo_attachments_dir(&self.dir));
            let result = change(&reg, &mut data, &mut blobs)?;
            data.validate()?;
            if data.items != original {
                json_file::save(&path, &data)?;
            }
            let deleted = blobs
                .committed(&data)
                .context("todos saved but attachment cleanup failed")?;
            Ok((result, deleted))
        };
        let mut pending = Some(write);
        if matches!(locks, Locks::Todos) {
            // A pending archive requires both locks. Drop the inner lock before retrying.
            let result = json_file::locked(&path, || {
                if self.intent().try_exists()? {
                    return Ok(None);
                }
                pending.take().context("missing todo mutation")?().map(Some)
            })?;
            if let Some(result) = result {
                return Ok(result);
            }
        }
        json_file::locked(&paths::registry_json(&self.dir), || {
            json_file::locked(&path, pending.context("missing todo mutation")?)
        })
    }

    fn read<T>(&self, f: impl FnOnce(&Registry, &Data, &Views<'_>) -> Result<T>) -> Result<T> {
        let path = paths::todos_json(&self.dir);
        let registry = RegistryStore::new(&self.dir);
        let (reg, data) = if path.try_exists()? {
            json_file::locked(&path, || {
                let reg = registry.load()?;
                let mut data = self.load()?;
                self.project_releases(&reg, &mut data)?;
                Ok((reg, data))
            })?
        } else {
            (
                registry.load()?,
                Data {
                    version: 2,
                    items: vec![],
                },
            )
        };
        let dir = paths::todo_attachments_dir(&self.dir);
        f(&reg, &data, &Views::new(&reg, &dir, &data))
    }

    /// Open and finished items from one snapshot, including registry names and blocker state.
    pub fn snapshot(&self) -> Result<Vec<TodoView>> {
        self.read(|_, data, views| Ok(data.items.iter().map(|t| views.get(t)).collect()))
    }

    pub fn show(&self, reference: &str) -> Result<TodoView> {
        self.read(|_, data, views| Ok(views.get(&data.items[data.resolve(reference)?])))
    }

    pub fn family(&self, reference: &str) -> Result<(TodoView, Option<TodoView>, Vec<TodoView>)> {
        self.read(|_, data, views| {
            let item = &data.items[data.resolve(reference)?];
            let parent = data
                .items
                .iter()
                .find(|t| Some(&t.id) == item.parent.as_ref());
            let children = data
                .items
                .iter()
                .filter(|t| t.parent.as_ref() == Some(&item.id))
                .map(|t| views.get(t))
                .collect();
            Ok((views.get(item), parent.map(|t| views.get(t)), children))
        })
    }

    pub fn list(&self, query: Query<'_>) -> Result<Vec<TodoView>> {
        self.read(|reg, data, views| {
            let tags = tags(query.tags)?;
            let text = query.text.map(str::to_lowercase);
            let mut result: Vec<_> = data
                .items
                .iter()
                .filter(|t| {
                    query.done == t.done_at.is_some()
                        && query.scope.matches(reg, t, query.only, query.ready)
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
            result.sort_by(|a, b| {
                b.done_at
                    .cmp(&a.done_at)
                    .then(a.created_at.cmp(&b.created_at))
                    .then(a.id.cmp(&b.id))
            });
            Ok(result)
        })
    }

    pub fn add(&self, new: NewTodo<'_>) -> Result<TodoView> {
        let (view, _) = self.update(Locks::Both, |reg, data, blobs| {
            let explicit = new.target.map(|t| t.resolve(reg)).transpose()?;
            let (parent, (space, repo, workspace)) = if let Some(reference) = &new.parent {
                let parent = &data.items[data.resolve(reference)?];
                let location = parent.active_location(reg)?;
                ensure!(explicit.as_ref().is_none_or(|s| s == &location), "explicit scope conflicts with --parent [{}]", parent.id);
                (Some(parent.id.clone()), location)
            } else {
                (None, explicit.context("specify --parent REF, --repo R [--space S], --space S, -w or --workspace [REF]")?)
            };
            let now = Utc::now();
            let mut item = Todo {
                id: data.mint()?,
                parent,
                space,
                repo,
                workspace,
                title: title(new.title)?,
                body: new.body,
                tags: tags(new.tags)?,
                blocked_by: data.blockers(new.after)?,
                claimed_by: None,
                done_at: None,
                done_by: None,
                completion: None,
                notes: vec![],
                attachments: vec![],
                created_at: now,
                updated_at: now,
                updated_by: Some(new.actor.clone()),
                ownership: Uuid::new_v4(),
                revision: Uuid::new_v4(),
            };
            if new.claim {
                item.claim(reg, &new.actor, false)?;
            }
            blobs.attach(&mut item.attachments, new.attachments)?;
            let i = data.items.len();
            data.items.push(item);
            Ok(Views::new(reg, &blobs.dir, data).get(&data.items[i]))
        })?;
        Ok(view)
    }

    pub fn reopen(&self, reference: &str, actor: Actor) -> Result<Mutation> {
        self.change(reference, actor, Change::Reopen)
    }

    pub fn done(&self, reference: &str, actor: Actor) -> Result<Mutation> {
        self.change(reference, actor, Change::Done)
    }

    pub fn rm(&self, id: &str) -> Result<TodoView> {
        ensure!(
            model::lower_hex(id, 6),
            "rm requires an exact six-digit lowercase todo ID"
        );
        let (removed, _) = self.update(Locks::Todos, |reg, data, blobs| {
            let i = data.resolve(id)?;
            let view = Views::new(reg, &blobs.dir, data).get(&data.items[i]);
            ensure!(
                view.children.is_empty(),
                "cannot remove [{id}]. Reparent or remove its children first: {}",
                view.children.join(", ")
            );
            blobs.removed = data
                .items
                .remove(i)
                .attachments
                .into_iter()
                .map(|f| f.name)
                .collect();
            Ok(view)
        })?;
        Ok(removed)
    }

    pub fn gc(&self) -> Result<Gc> {
        let (mut result, deleted) = self.update(Locks::Both, |reg, data, blobs| {
            let mut result = Gc::default();
            let ids: HashSet<_> = data.items.iter().map(|t| t.id.clone()).collect();
            for t in &mut data.items {
                let stale = t.claim_state(reg) == Some("stale");
                if stale {
                    t.claimed_by = None;
                    t.ownership = Uuid::new_v4();
                    result.cleared_claims.push(t.id.clone());
                }
                let before = t.blocked_by.len();
                t.blocked_by.retain(|b| {
                    if ids.contains(b) {
                        return true;
                    }
                    result.dropped_blockers.push(b.clone());
                    false
                });
                if stale || before != t.blocked_by.len() {
                    t.touch(None);
                }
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
