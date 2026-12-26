use super::model::Todo;
use crate::registry::{Registry, Workspace};
use anyhow::{ensure, Context, Result};
use std::collections::HashSet;
use std::path::Path;
use uuid::Uuid;

fn linked_repos(reg: &Registry, w: &Workspace) -> HashSet<Uuid> {
    let kb = reg.spaces.get(&w.space).and_then(|s| s.kb);
    w.repos
        .iter()
        .map(|l| l.repo)
        .filter(|id| Some(*id) != kb)
        .collect()
}

#[derive(Debug, Clone, Copy)]
pub enum Target<'a> {
    Space(&'a str),
    Repo(&'a str),
    Workspace(Option<&'a str>),
    Auto,
}

pub(super) fn workspace(reg: &Registry, cwd: &Path, reference: Option<&str>) -> Result<Uuid> {
    let id = reg.resolve(cwd, reference)?;
    ensure!(
        reg.workspaces[&id].archived_at.is_none(),
        "workspace {id} is archived"
    );
    Ok(id)
}

impl Target<'_> {
    pub(super) fn resolve(
        self,
        reg: &Registry,
        cwd: &Path,
    ) -> Result<(String, Option<Uuid>, Option<Uuid>)> {
        let id = match self {
            Self::Space(s) => {
                ensure!(reg.spaces.contains_key(s), "unknown space {s:?}");
                return Ok((s.into(), None, None));
            }
            Self::Workspace(r) => {
                let id = workspace(reg, cwd, r)?;
                return Ok((reg.workspaces[&id].space.clone(), None, Some(id)));
            }
            Self::Repo(r) => reg.resolve_repo(cwd, r, None)?,
            Self::Auto => {
                let guidance = "select a target with --repo, --workspace (-w) or --space";
                let w = &reg.workspaces[&workspace(reg, cwd, None).context(guidance)?];
                let repos = linked_repos(reg, w);
                ensure!(repos.len() == 1, "expected one linked repo, {guidance}");
                *repos.iter().next().context(guidance)?
            }
        };
        let r = &reg.repos[&id];
        ensure!(r.archived_at.is_none(), "repo {id} is archived");
        Ok((r.space.clone(), Some(id), None))
    }
}

#[derive(Default)]
pub struct Scope<'a> {
    pub all: bool,
    pub space: Option<&'a str>,
    pub repo: Option<&'a str>,
    pub only_space: bool,
    pub only_repo: bool,
    pub workspace: Option<Option<&'a str>>,
}

pub(super) enum Selection {
    All,
    Targets(HashSet<Uuid>),
    Space(String, bool),
}

impl Selection {
    pub fn matches(&self, t: &Todo) -> bool {
        match self {
            Self::All => true,
            Self::Targets(ids) => t.repo.or(t.workspace).is_some_and(|id| ids.contains(&id)),
            Self::Space(name, only) => {
                t.space == *name && (!only || t.repo.or(t.workspace).is_none())
            }
        }
    }
    fn repo(reg: &Registry, id: Uuid, only: bool) -> Self {
        let mut ids = HashSet::from([id]);
        if !only {
            ids.extend(
                reg.workspaces
                    .iter()
                    .filter(|(_, w)| w.repos.iter().any(|l| l.repo == id))
                    .map(|(id, _)| *id),
            );
        }
        Self::Targets(ids)
    }
}

impl Scope<'_> {
    pub(super) fn select(&self, reg: &Registry, cwd: &Path) -> Result<Selection> {
        if self.all {
            return Ok(Selection::All);
        }
        if let Some(r) = self.workspace {
            return Ok(Selection::Targets(HashSet::from([reg.resolve(cwd, r)?])));
        }
        if let Some(s) = self.space {
            ensure!(reg.spaces.contains_key(s), "unknown space {s:?}");
        }
        if let Some(r) = self.repo {
            return Ok(Selection::repo(
                reg,
                reg.resolve_repo(cwd, r, self.space)?,
                self.only_repo,
            ));
        }
        if let Some(s) = self.space.filter(|_| !self.only_repo) {
            return Ok(Selection::Space(s.into(), self.only_space));
        }
        let cwd = cwd.canonicalize().context("resolving current directory")?;
        if !self.only_space {
            if let Some((id, w)) = reg.containing(&cwd) {
                let mut ids = linked_repos(reg, w);
                if self.only_repo {
                    ensure!(
                        ids.len() == 1 && self.space.is_none_or(|s| s == w.space),
                        "specify --repo <repo>"
                    )
                } else {
                    ids.insert(id);
                }
                return Ok(Selection::Targets(ids));
            }
            if let Some((id, _)) = reg.repos.iter().find(|(id, r)| {
                self.space.is_none_or(|s| s == r.space)
                    && cwd.starts_with(reg.spaces[&r.space].repo_path(**id))
            }) {
                return Ok(Selection::repo(reg, *id, self.only_repo));
            }
        }
        ensure!(!self.only_repo, "specify --repo <repo>");
        if let Some(s) = reg.space_at(&cwd) {
            return Ok(Selection::Space(s.into(), self.only_space));
        }
        ensure!(!self.only_space, "outside spaces, specify --space <space>");
        Ok(Selection::All)
    }
}
