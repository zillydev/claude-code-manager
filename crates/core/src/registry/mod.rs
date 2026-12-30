//! The local registry publishes a validated snapshot under a single writer lock.
mod archive;
mod automation;
mod catalog;
mod copies;
mod create;
mod file;
pub(crate) mod git;
pub mod guard;
pub mod kb;
mod kinds;
mod labels;
mod land;
mod linked;
mod locks;
mod mutate;
mod open;
mod removal;
mod reopen;
mod resolve;
mod sessions;
mod space;
mod sync;
mod template;

pub use archive::{CopyBlocker, Restored};
pub use catalog::{Catalog, CatalogEntry};
pub use create::NewWorkspace;
pub use kinds::{KindSettings, WorkspaceKind};
pub use land::Landed;
pub use locks::ArchiveLease;
pub use open::Opened;

use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Component, PathBuf};
use uuid::Uuid;

pub use file::{Held,ArchiveBlocker, ArchiveOptions, ArchiveResult, RegistryStore};
use labels::{aliases, label};
pub use mutate::{AliasConflict, Edit};
pub use sessions::{Selection, SessionIndex, Work, WorkFilter};
pub(crate) use space::validate_space_name;
pub use space::SpaceConfig;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Space {
    pub root: PathBuf,
    pub kinds: Vec<WorkspaceKind>,
    pub harness: Uuid,
    pub kb: Option<Uuid>,
}

impl Space {
    pub fn repo_path(&self, id: Uuid) -> PathBuf {
        self.root.join("repos").join(id.to_string())
    }

    /// The folder a checkout of `id` gets unless one is chosen: `kb` for the knowledge base, whatever its name.
    fn checkout_dir<'a>(&self, id: Uuid, repo: &'a Repo) -> &'a str {
        if Some(id) == self.kb {
            "kb"
        } else {
            &repo.name
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repo {
    pub space: String,
    pub name: String,
    pub aliases: Vec<String>,
    pub github_id: Option<String>,
    pub url: String,
    pub created_at: DateTime<Utc>,
    pub archived_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub repo: Uuid,
    pub dir: String,
    pub branch: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workspace {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former_paths: Vec<PathBuf>,
    pub kind: String,
    pub space: String,
    pub path: PathBuf,
    pub name: String,
    pub aliases: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub archived_at: Option<DateTime<Utc>>,
    /// The repo it is grouped under, whichever worktrees it has open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_repo: Option<Uuid>,
    /// Its open worktrees, or once archived, the ones to restore, each with its branch.
    pub repos: Vec<Link>,
    /// The repos it is done with, the knowledge base aside, which still find it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub landed_repos: Vec<Uuid>,
    /// `NewWorkspace::creation` as it was made, so asking again finds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creation: Option<Uuid>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    version: u64,
    pub spaces: BTreeMap<String, Space>,
    pub repos: BTreeMap<Uuid, Repo>,
    pub workspaces: BTreeMap<Uuid, Workspace>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            version: 1,
            spaces: BTreeMap::new(),
            repos: BTreeMap::new(),
            workspaces: BTreeMap::new(),
        }
    }
}

impl Registry {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            "unsupported registry.json version {}",
            self.version
        );
        let mut roots = HashSet::new();
        for (key, s) in &self.spaces {
            validate_space_name(key)?;
            kinds::validate(&s.kinds)?;
            ensure!(
                s.root.is_absolute()
                    && !s.root.components().any(|c| c == Component::ParentDir)
                    && roots.insert(&s.root),
                "invalid or duplicate root for {key}"
            );
            ensure!(Some(s.harness) != s.kb, "harness and kb must be distinct");
            for id in [Some(s.harness), s.kb].into_iter().flatten() {
                ensure!(
                    self.repos.get(&id).is_some_and(|r| r.space == *key),
                    "missing repo {id} in space {key}"
                );
            }
        }
        let mut names = HashSet::new();
        for (id, r) in &self.repos {
            ensure!(
                id.get_version_num() == 7
                    && self.spaces.contains_key(&r.space)
                    && !r.url.trim().is_empty(),
                "invalid repo {id}"
            );
            for name in std::iter::once(&r.name).chain(&r.aliases) {
                ensure!(
                    label(name, false)? == name && names.insert((&r.space, name.to_lowercase())),
                    "invalid or duplicate repo label {name}"
                );
            }
        }
        let mut folders: BTreeMap<_, _> = self
            .workspaces
            .iter()
            .map(|(id, w)| (sessions::folder_key(&w.path), id))
            .collect();
        for (id, w) in &self.workspaces {
            for path in &w.former_paths {
                ensure!(
                    path.is_absolute() && !path.components().any(|c| c == Component::ParentDir),
                    "invalid former path {}",
                    path.display()
                );
                ensure!(
                    folders.insert(sessions::folder_key(path), id).is_none(),
                    "duplicate workspace folder {}",
                    path.display()
                );
            }
        }
        names.clear();
        for (id, w) in &self.workspaces {
            let s = self
                .spaces
                .get(&w.space)
                .context("unknown workspace space")?;
            ensure!(
                id.get_version_num() == 7
                    && !self.repos.contains_key(id)
                    && w.path == s.root.join("w").join(id.to_string()),
                "invalid workspace id or path for {id}"
            );
            for path in &w.former_paths {
                for parent in sessions::folder_key(path).ancestors().skip(1) {
                    if let Some(other) = folders.get(parent) {
                        ensure!(
                            *other == id,
                            "former path {} belongs to workspace {other}",
                            path.display()
                        );
                    }
                }
            }
            ensure!(kinds::valid_key(&w.kind), "invalid workspace kind");
            ensure!(label(&w.name, true)? == w.name, "untrimmed workspace name");
            names.insert((&w.space, w.name.to_lowercase()));
            if let Some(repo) = w.linked_repo {
                ensure!(
                    self.repos.get(&repo).is_some_and(|r| r.space == w.space),
                    "workspace {id} is linked to repo {repo}, which space {} does not have",
                    w.space
                );
                ensure!(
                    Some(repo) != s.kb,
                    "workspace {id} is linked to the knowledge base of space {}",
                    w.space
                );
            }
            let mut landed = HashSet::new();
            for repo in &w.landed_repos {
                ensure!(
                    self.repos.get(repo).is_some_and(|r| r.space == w.space),
                    "workspace {id} landed repo {repo}, which space {} does not have",
                    w.space
                );
                ensure!(
                    Some(*repo) != s.kb,
                    "workspace {id} lists the knowledge base of space {} as landed",
                    w.space
                );
                ensure!(
                    landed.insert(repo),
                    "workspace {id} lists landed repo {repo} twice"
                );
            }
            let mut dirs = HashSet::new();
            for link in &w.repos {
                ensure!(
                    self.repos
                        .get(&link.repo)
                        .is_some_and(|r| r.space == w.space),
                    "missing repo registration for {} linked to {}. Restore the entry from a registry.json backup before running ccm repo ls",
                    link.repo, w.path.join("worktrees").join(&link.dir).display()
                );
                ensure!(
                    !matches!(link.dir.as_str(), "" | "." | "..")
                        && !link.dir.contains('/')
                        && dirs.insert(&link.dir),
                    "invalid workspace repo directory"
                );
                ensure!(
                    w.archived_at.is_some() || link.branch.is_none(),
                    "active workspace cannot record branches"
                );
            }
        }
        for w in self.workspaces.values() {
            for alias in &w.aliases {
                ensure!(
                    label(alias, false)? == alias && names.insert((&w.space, alias.to_lowercase())),
                    "invalid or duplicate workspace alias {alias:?}"
                );
            }
        }
        Ok(())
    }
}

#[cfg(any(test, feature = "testkit"))]
pub mod testkit;
#[cfg(test)]
mod tests;
