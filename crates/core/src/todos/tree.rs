use super::{scope::Location, Actor, Claim, Data, Registry, Target, UndoReceipt};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

pub(super) enum Destination<'a> {
    Move(&'a Target),
    Archive(Uuid),
    Parent(Option<&'a str>),
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct TreeUndo {
    before: Location,
    after: Location,
    parent: Option<String>,
    members: HashMap<String, Member>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Member {
    before_id: Uuid,
    after_id: Uuid,
    completion: Option<Uuid>,
    claim: Option<Claim>,
}

impl Data {
    fn subtree(&self, root: usize) -> Vec<usize> {
        let mut children: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, t) in self.items.iter().enumerate() {
            if let Some(parent) = &t.parent {
                children.entry(parent).or_default().push(i);
            }
        }
        let mut indices = vec![root];
        let mut cursor = 0;
        while cursor < indices.len() {
            if let Some(next) = children.get(self.items[indices[cursor]].id.as_str()) {
                indices.extend(next);
            }
            cursor += 1;
        }
        indices
    }

    pub(super) fn relocate(
        &mut self,
        root: usize,
        reg: &Registry,
        actor: &Actor,
        destination: Destination<'_>,
    ) -> Result<Option<TreeUndo>> {
        let indices = self.subtree(root);
        let t = &self.items[root];
        let before = t.location();
        let (after, parent) = match destination {
            Destination::Move(target) => {
                let after = target.resolve(reg)?;
                let parent = if before == after {
                    t.parent.clone()
                } else {
                    None
                };
                (after, parent)
            }
            Destination::Archive(id) => {
                ensure!(
                    t.workspace == Some(id),
                    "todo is no longer in this workspace"
                );
                let w = reg.workspaces.get(&id).context("unknown workspace")?;
                let target = w
                    .linked_repo
                    .map(Target::Repo)
                    .unwrap_or_else(|| Target::Space(w.space.clone()));
                (target.resolve(reg)?, None)
            }
            Destination::Parent(Some(reference)) => {
                let i = self.resolve(reference)?;
                ensure!(
                    !indices.contains(&i),
                    "parent cycle: cannot attach a todo to itself or its descendant"
                );
                let p = &self.items[i];
                (p.active_location(reg)?, Some(p.id.clone()))
            }
            Destination::Parent(None) => (before.clone(), None),
        };
        if before == after && t.parent == parent {
            return Ok(None);
        }
        let mut undo = TreeUndo {
            before,
            after,
            parent: t.parent.clone(),
            members: HashMap::new(),
        };
        self.items[root].parent = parent;
        for i in indices {
            let t = &mut self.items[i];
            let before_id = t.ownership;
            let claim = t.claimed_by.clone();
            if undo.before != undo.after {
                (t.space, t.repo, t.workspace) = undo.after.clone();
                if matches!(destination, Destination::Archive(_))
                    || t.claim_state(reg) == Some("stale")
                {
                    t.claimed_by = None;
                }
            }
            if i == root || undo.before != undo.after {
                t.ownership = Uuid::new_v4();
                t.touch(Some(actor.clone()));
            }
            undo.members.insert(
                t.id.clone(),
                Member {
                    before_id,
                    after_id: t.ownership,
                    completion: t.completion,
                    claim,
                },
            );
        }
        Ok(Some(undo))
    }

    pub(super) fn restore_tree(
        &mut self,
        root: usize,
        reg: &Registry,
        actor: &Actor,
        undo: &TreeUndo,
        receipt: &UndoReceipt,
    ) -> Result<bool> {
        let indices = self.subtree(root);
        // A new child has no ownership token in the receipt and must never hitch a ride on Undo.
        ensure!(
            indices.len() == undo.members.len() && self.items[root].location() == undo.after,
            receipt.stale()
        );
        if let Some(parent) = &undo.parent {
            let i = self.resolve(parent).map_err(|_| receipt.stale())?;
            ensure!(
                !indices.contains(&i) && self.items[i].location() == undo.before,
                receipt.stale()
            );
        }
        if undo.before != undo.after || undo.parent.is_some() {
            let target = Target::from_location(&undo.before);
            ensure!(
                target.resolve(reg).ok().as_ref() == Some(&undo.before),
                receipt.stale()
            );
        }
        let mut skipped = false;
        for i in indices {
            let t = &mut self.items[i];
            let member = undo.members.get(&t.id).ok_or_else(|| receipt.stale())?;
            ensure!(
                member.after_id == t.ownership && member.completion == t.completion,
                receipt.stale()
            );
            if i == root {
                t.parent.clone_from(&undo.parent);
            }
            if undo.before != undo.after {
                (t.space, t.repo, t.workspace) = undo.before.clone();
                skipped |= t.restore_claim(reg, &member.claim);
            }
            if i == root || undo.before != undo.after {
                t.ownership = member.before_id;
                t.touch(Some(actor.clone()));
            }
        }
        Ok(skipped)
    }
}
