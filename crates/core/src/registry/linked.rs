use super::{RegistryStore, Workspace};
use anyhow::{ensure, Context, Result};
use std::collections::HashSet;
use uuid::Uuid;

impl Workspace {
    /// Whether it is linked to one of `repos`, has one open or landed one.
    pub fn in_any(&self, repos: &HashSet<Uuid>) -> bool {
        let open = self.repos.iter().map(|l| l.repo);
        open.chain(self.landed_repos.iter().copied())
            .chain(self.linked_repo)
            .any(|id| repos.contains(&id))
    }
}

impl RegistryStore {
    /// Groups workspace `id` under the repo `query` names, whose files it leaves alone.
    pub fn link_repo(&self, id: Uuid, query: &str) -> Result<Workspace> {
        let (w, _) = self.location(id)?;
        w.active()?;
        let repo = match self.load()?.registered_repo(&w.space, query) {
            Some(repo) => repo,
            None => self.repo_id(&w.space, query)?,
        };
        self.update(|reg, _| {
            let w = reg.workspaces.get_mut(&id).context("unknown workspace")?;
            w.active()?;
            let space = &reg.spaces[&w.space];
            let r = reg.repos.get(&repo).context("unknown repo")?;
            ensure!(
                Some(repo) != space.kb,
                "{} is the knowledge base of space {}, which no workspace is linked to",
                r.name,
                w.space
            );
            ensure!(
                r.archived_at.is_none(),
                "{} is archived. Run ccm repo unarchive {}",
                r.name,
                r.name
            );
            w.linked_repo = Some(repo);
            Ok(w.clone())
        })
    }

    /// Makes workspace `id` stand alone, its worktrees left open.
    pub fn unlink_repo(&self, id: Uuid) -> Result<Workspace> {
        self.update(|reg, _| {
            let w = reg.workspaces.get_mut(&id).context("unknown workspace")?;
            w.active()?;
            w.linked_repo = None;
            Ok(w.clone())
        })
    }
}

#[cfg(test)]
mod tests;
