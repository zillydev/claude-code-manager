use super::{
    model, tags, title,
    tree::{Destination, TreeUndo},
    Actor, Blobs, Claim, Data, Locks, Note, Registry, Target, Todo, TodoStore, TodoView, Views,
};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

pub enum Change<'a> {
    Edit {
        title: Option<&'a str>,
        body: Option<&'a str>,
        add: &'a [String],
        remove: &'a [String],
    },
    SetTags(&'a [String]),
    Move(Target),
    Reparent(Option<String>),
    ArchiveMove(Uuid),
    Note(&'a str),
    Block(&'a [String]),
    Unblock(&'a str),
    Claim {
        force: bool,
    },
    Unclaim,
    Attach(&'a [PathBuf]),
    AttachBytes {
        name: &'a str,
        bytes: &'a [u8],
    },
    Detach(&'a str),
    Done,
    Reopen,
    Undo(&'a UndoReceipt),
}

#[derive(Default)]
pub struct Expected<'a> {
    pub updated_at: Option<DateTime<Utc>>,
    pub title: Option<&'a str>,
    pub body: Option<Option<&'a str>>,
    pub tags: Option<&'a [String]>,
    pub claim: Option<Option<&'a Claim>>,
    pub workspace: Option<Option<Uuid>>,
    pub revision: Option<Uuid>,
}

#[derive(Debug)]
pub struct Conflict(pub Box<TodoView>);

impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "todo [{}] changed. Review the current value before retrying",
            self.0.id
        )
    }
}
impl std::error::Error for Conflict {}

#[derive(Debug)]
pub struct StaleUndo {
    pub id: String,
}

impl std::fmt::Display for StaleUndo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cannot undo because this todo changed")
    }
}

impl std::error::Error for StaleUndo {}

impl Expected<'_> {
    fn matches(&self, t: &Todo) -> bool {
        self.updated_at.is_none_or(|v| v == t.updated_at)
            && self.title.is_none_or(|v| v == t.title)
            && self.body.is_none_or(|v| v == t.body.as_deref())
            && self.tags.is_none_or(|v| v == t.tags)
            && self.claim.is_none_or(|v| v == t.claimed_by.as_ref())
            && self.workspace.is_none_or(|v| v == t.workspace)
            && self.revision.is_none_or(|v| v == t.revision)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UndoReceipt {
    id: String,
    inverse: Inverse,
}

impl UndoReceipt {
    pub(super) fn stale(&self) -> StaleUndo {
        StaleUndo {
            id: self.id.clone(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
enum Inverse {
    Done {
        completion: Uuid,
        claim: Option<Claim>,
        before_id: Uuid,
        after_id: Uuid,
    },
    Reopen {
        done_at: DateTime<Utc>,
        done_by: Actor,
        completion: Uuid,
        note: DateTime<Utc>,
        before_id: Uuid,
        after_id: Uuid,
    },
    Tree(TreeUndo),
    Release {
        claim: Option<Claim>,
        before_id: Uuid,
        after_id: Uuid,
    },
    Tags {
        before: Vec<String>,
        after: Vec<String>,
    },
}

#[derive(Debug)]
pub struct Mutation {
    pub item: TodoView,
    pub receipt: Option<UndoReceipt>,
    pub skipped_claim: bool,
}

impl TodoStore {
    pub fn change(&self, reference: &str, actor: Actor, change: Change<'_>) -> Result<Mutation> {
        self.conditional(reference, actor, change, Expected::default())
    }

    pub fn undo(&self, receipt: &UndoReceipt, actor: Actor) -> Result<Mutation> {
        self.change(&receipt.id, actor, Change::Undo(receipt))
    }

    pub fn conditional(
        &self,
        reference: &str,
        actor: Actor,
        change: Change<'_>,
        expected: Expected<'_>,
    ) -> Result<Mutation> {
        let locks = match change {
            Change::Move(_)
            | Change::Reparent(_)
            | Change::ArchiveMove(_)
            | Change::Claim { .. }
            | Change::Reopen
            | Change::Undo(_) => Locks::Both,
            _ => Locks::Todos,
        };
        let (result, _) = self.update(locks, |reg, data, blobs| {
            let i = match &change {
                Change::Undo(receipt) => data.resolve(reference).map_err(|_| receipt.stale())?,
                _ => data.resolve(reference)?,
            };
            let current = &data.items[i];
            if !expected.matches(current) {
                return Err(
                    Conflict(Box::new(Views::new(reg, &blobs.dir, data).get(current))).into(),
                );
            }
            let (receipt, skipped_claim) = data.apply(i, reg, blobs, &actor, &change)?;
            let item = Views::new(reg, &blobs.dir, data).get(&data.items[i]);
            Ok(Mutation {
                item,
                receipt,
                skipped_claim,
            })
        })?;
        Ok(result)
    }
}

impl Todo {
    pub(super) fn claim(&mut self, reg: &Registry, actor: &Actor, force: bool) -> Result<()> {
        let c = Claim {
            workspace: actor.workspace.context("claim needs a workspace")?,
            session: actor.session.clone(),
            at: Utc::now(),
        };
        ensure!(
            self.eligible(reg, &c),
            "claim requires an active workspace in this space. Workspace todos require their own workspace and a session"
        );
        if let Some(old) = &self.claimed_by {
            if old.actor() == *actor {
                return Ok(());
            }
            let adopting = old.workspace == c.workspace && old.session.is_none();
            ensure!(
                force || adopting || !self.eligible(reg, old),
                "already claimed by {} ({}) session {} for {}s, use --force to take over",
                reg.workspaces
                    .get(&old.workspace)
                    .map_or("unknown", |w| w.name.as_str()),
                old.workspace,
                old.session.as_deref().unwrap_or("none"),
                (c.at - old.at).num_seconds().max(0)
            );
        }
        self.claimed_by = Some(c);
        Ok(())
    }

    fn reopen(&mut self, reg: &Registry, author: Option<&Actor>) -> Result<()> {
        if self.workspace.is_some() || self.repo.is_some() {
            self.active_location(reg)?;
        }
        let at = self.done_at.take().context("todo is already open")?;
        let owner = self.done_by.take().context("missing completion actor")?;
        self.completion = None;
        if let Some(actor) = author {
            let workspace = owner.workspace.map(|id| {
                reg.workspaces
                    .get(&id)
                    .map(|w| w.name.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| id.to_string())
            });
            let by = match (workspace, owner.session) {
                (Some(w), Some(s)) => format!("{w} · {s}"),
                (Some(name), None) | (None, Some(name)) => name,
                (None, None) => "you".to_owned(),
            };
            self.notes.push(Note {
                at: Utc::now(),
                author: Some(actor.clone()),
                text: format!("Reopened. Was done {at} by {by}"),
            });
        }
        Ok(())
    }

    pub(super) fn restore_claim(&mut self, reg: &Registry, claim: &Option<Claim>) -> bool {
        self.claimed_by = claim.clone().filter(|c| self.eligible(reg, c));
        claim.is_some() && self.claimed_by.is_none()
    }

    fn receipt(&self, old: &Todo, change: &Change<'_>) -> Option<UndoReceipt> {
        let inverse = match change {
            Change::Done => Inverse::Done {
                completion: self.completion?,
                claim: old.claimed_by.clone(),
                before_id: old.ownership,
                after_id: self.ownership,
            },
            Change::Reopen => Inverse::Reopen {
                done_at: old.done_at?,
                done_by: old.done_by.clone()?,
                completion: old.completion?,
                note: self.notes.last()?.at,
                before_id: old.ownership,
                after_id: self.ownership,
            },
            Change::Unclaim => Inverse::Release {
                claim: old.claimed_by.clone(),
                before_id: old.ownership,
                after_id: self.ownership,
            },
            Change::SetTags(_)
            | Change::Edit {
                title: None,
                body: None,
                ..
            } => Inverse::Tags {
                before: old.tags.clone(),
                after: self.tags.clone(),
            },
            _ => return None,
        };
        Some(UndoReceipt {
            id: self.id.clone(),
            inverse,
        })
    }
}

impl Data {
    fn move_tree(
        &mut self,
        i: usize,
        reg: &Registry,
        actor: &Actor,
        destination: Destination<'_>,
    ) -> Result<(Option<UndoReceipt>, bool)> {
        let receipt = self
            .relocate(i, reg, actor, destination)?
            .map(|tree| UndoReceipt {
                id: self.items[i].id.clone(),
                inverse: Inverse::Tree(tree),
            });
        Ok((receipt, false))
    }

    fn apply(
        &mut self,
        i: usize,
        reg: &Registry,
        blobs: &mut Blobs,
        actor: &Actor,
        change: &Change<'_>,
    ) -> Result<(Option<UndoReceipt>, bool)> {
        let old = &self.items[i];
        let mut t = old.clone();
        let mut skipped_claim = false;
        if t.done_at.is_some() {
            ensure!(
                matches!(
                    change,
                    Change::Move(_)
                        | Change::Reparent(_)
                        | Change::Done
                        | Change::Reopen
                        | Change::Undo(_)
                        | Change::Note(_)
                        | Change::Attach(_)
                        | Change::AttachBytes { .. }
                        | Change::Detach(_)
                        | Change::SetTags(_)
                        | Change::Edit {
                            title: None,
                            body: None,
                            ..
                        }
                ),
                "reopen this todo before changing it"
            );
        }
        match change {
            Change::Edit {
                title: name,
                body,
                add,
                remove,
            } => {
                ensure!(
                    name.is_some() || body.is_some() || !add.is_empty() || !remove.is_empty(),
                    "specify at least one edit flag"
                );
                if let Some(s) = name {
                    t.title = title(s)?;
                }
                if let Some(s) = body {
                    t.body = (!s.is_empty()).then(|| (*s).to_owned());
                }
                t.tags.extend_from_slice(add);
                t.tags = tags(&t.tags)?;
                let remove = tags(remove)?;
                t.tags.retain(|s| !remove.contains(s));
            }
            Change::SetTags(values) => t.tags = tags(values)?,
            Change::Move(target) => {
                return self.move_tree(i, reg, actor, Destination::Move(target))
            }
            Change::Reparent(parent) => {
                return self.move_tree(i, reg, actor, Destination::Parent(parent.as_deref()))
            }
            Change::ArchiveMove(id) => {
                return self.move_tree(i, reg, actor, Destination::Archive(*id))
            }
            Change::Note(text) => t.notes.push(Note {
                at: Utc::now(),
                text: text.trim().to_owned(),
                author: Some(actor.clone()),
            }),
            Change::Block(refs) => {
                for id in self.blockers(refs)? {
                    if !t.blocked_by.contains(&id) {
                        t.blocked_by.push(id);
                    }
                }
            }
            Change::Unblock(r) => {
                let key = model::reference(r)?;
                let id = if t.blocked_by.contains(&key) {
                    key
                } else {
                    self.items[self.resolve(r)?].id.clone()
                };
                ensure!(
                    t.blocked_by.contains(&id),
                    "{id} is not a blocker of {}",
                    t.id
                );
                t.blocked_by.retain(|b| *b != id);
            }
            Change::Claim { force } => t.claim(reg, actor, *force)?,
            Change::Unclaim => t.claimed_by = None,
            Change::Attach(files) => blobs.attach(&mut t.attachments, files)?,
            Change::AttachBytes { name, bytes } => blobs.bytes(&mut t.attachments, name, bytes)?,
            Change::Detach(blob) => blobs.detach(&mut t.attachments, blob)?,
            Change::Done => {
                if t.done_at.is_none() {
                    t.done_at = Some(Utc::now());
                    t.done_by = Some(
                        t.claimed_by
                            .take()
                            .map(|c| c.actor())
                            .unwrap_or_else(|| actor.clone()),
                    );
                    t.completion = Some(Uuid::new_v4());
                }
            }
            Change::Reopen => {
                t.reopen(reg, Some(actor))?;
                t.ownership = Uuid::new_v4();
            }
            Change::Undo(receipt) => {
                ensure!(receipt.id == t.id, receipt.stale());
                match &receipt.inverse {
                    Inverse::Tree(tree) => {
                        return Ok((None, self.restore_tree(i, reg, actor, tree, receipt)?))
                    }
                    Inverse::Done {
                        completion,
                        claim,
                        before_id,
                        after_id,
                    } => {
                        ensure!(t.completion == Some(*completion), receipt.stale());
                        t.reopen(reg, None)?;
                        skipped_claim = t.restore_claim(reg, claim);
                        // An intervening move owns its own token, even on a finished todo.
                        if t.ownership == *after_id && !skipped_claim {
                            t.ownership = *before_id;
                        }
                    }
                    Inverse::Reopen {
                        done_at,
                        done_by,
                        completion,
                        note,
                        before_id,
                        after_id,
                    } => {
                        ensure!(
                            t.done_at.is_none() && t.ownership == *after_id,
                            receipt.stale()
                        );
                        t.done_at = Some(*done_at);
                        t.done_by = Some(done_by.clone());
                        t.completion = Some(*completion);
                        t.notes.retain(|n| n.at != *note);
                        t.ownership = *before_id;
                    }
                    Inverse::Release {
                        claim,
                        before_id,
                        after_id,
                    } => {
                        ensure!(
                            t.done_at.is_none() && t.ownership == *after_id,
                            receipt.stale()
                        );
                        t.ownership = *before_id;
                        skipped_claim = t.restore_claim(reg, claim);
                    }
                    Inverse::Tags { before, after } => {
                        ensure!(t.tags == *after, receipt.stale());
                        t.tags.clone_from(before);
                    }
                }
            }
        }
        if t == *old {
            return Ok((None, false));
        }
        if t.ownership == old.ownership && t.claimed_by != old.claimed_by {
            t.ownership = Uuid::new_v4();
        }
        let receipt = t.receipt(old, change);
        t.touch(Some(actor.clone()));
        self.items[i] = t;
        Ok((receipt, skipped_claim))
    }
}
