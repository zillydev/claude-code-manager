use super::model::{Claim, Todo};
use crate::registry::Registry;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Space(String),
    Repo(Uuid),
    Workspace(Uuid),
}

pub(super) type Location = (String, Option<Uuid>, Option<Uuid>);

impl Target {
    pub(super) fn from_location((space, repo, workspace): &Location) -> Self {
        repo.map(Self::Repo)
            .or_else(|| workspace.map(Self::Workspace))
            .unwrap_or_else(|| Self::Space(space.clone()))
    }

    pub(super) fn resolve(&self, reg: &Registry) -> Result<Location> {
        match self {
            Self::Space(s) => {
                ensure!(reg.spaces.contains_key(s), "unknown space {s:?}");
                Ok((s.clone(), None, None))
            }
            Self::Workspace(id) => {
                let w = reg.workspaces.get(id).context("unknown workspace")?;
                ensure!(w.archived_at.is_none(), "workspace {id} is archived");
                Ok((w.space.clone(), None, Some(*id)))
            }
            Self::Repo(id) => {
                let r = reg.repos.get(id).context("unknown repo")?;
                ensure!(r.archived_at.is_none(), "repo {id} is archived");
                Ok((r.space.clone(), Some(*id), None))
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum Scope {
    All,
    Space(String),
    Repo(Uuid),
    Workspace(Uuid),
}

impl Scope {
    pub(super) fn matches(&self, reg: &Registry, t: &Todo, only: bool, ready: bool) -> bool {
        match self {
            Self::All => true,
            Self::Space(s) => s == &t.space && (!only || t.repo.or(t.workspace).is_none()),
            Self::Repo(id) => {
                t.repo == Some(*id)
                    || (!only
                        && !ready
                        && t.workspace
                            .and_then(|w| reg.workspaces.get(&w))
                            .is_some_and(|w| {
                                w.linked_repo == Some(*id)
                                    && (w.archived_at.is_none() || t.done_at.is_some())
                            }))
            }
            Self::Workspace(id) => {
                t.workspace == Some(*id)
                    || t.claimed_by.as_ref().is_some_and(|c| c.workspace == *id)
                    || t.done_by.as_ref().is_some_and(|a| a.workspace == Some(*id))
            }
        }
    }
}

impl Todo {
    pub(super) fn eligible(&self, reg: &Registry, c: &Claim) -> bool {
        reg.workspaces
            .get(&c.workspace)
            .is_some_and(|w| w.archived_at.is_none() && w.space == self.space)
            && self
                .workspace
                .is_none_or(|id| c.workspace == id && c.session.is_some())
    }
    pub(super) fn active_location(&self, reg: &Registry) -> Result<Location> {
        let location = self.location();
        ensure!(
            Target::from_location(&location).resolve(reg)? == location,
            "scope of todo [{}] changed",
            self.id
        );
        Ok(location)
    }
    pub(super) fn location(&self) -> Location {
        (self.space.clone(), self.repo, self.workspace)
    }
}
