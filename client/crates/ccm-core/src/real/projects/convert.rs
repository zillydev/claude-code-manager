use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use ccm_domain::backend::projects::{
    ArchiveBlocker, Held, ProjectsDoc, RepoRecord, SpaceView, WorkspaceKind, WorkspaceRecord, WorkspaceRepo,
};
use claude_code_manager_core::registry::{self as stored, Registry, Space, Workspace};
use uuid::Uuid;

/// The type each space's harness keeps for automations. One it does not name, or names wrongly, is none.
pub(super) fn automation_kinds(spaces: &BTreeMap<String, Space>) -> BTreeMap<String, String> {
    spaces.iter().filter_map(|(name, s)| Some((name.clone(), s.automation_kind().ok()??))).collect()
}

pub(super) fn doc(registry: Result<Registry, String>, automations: &BTreeSet<String>, kinds: &BTreeMap<String, String>) -> ProjectsDoc {
    let registry = match registry {
        Ok(registry) => registry,
        Err(error) => return ProjectsDoc { error: Some(error), ..ProjectsDoc::default() },
    };
    let spaces = registry
        .spaces
        .iter()
        .map(|(name, s)| SpaceView {
            kinds: s
                .kinds
                .iter()
                .map(|k| WorkspaceKind {
                    key: k.key.clone(),
                    title: k.settings.title.clone(),
                    by_repo: k.settings.by_repo,
                    default: k.settings.default,
                })
                .collect(),
            name: name.clone(),
            root: s.root.display().to_string(),
            harness: s.harness.to_string(),
            kb: s.kb.map(|id| id.to_string()),
            automation_kind: kinds.get(name).cloned(),
        })
        .collect();
    let repos = registry
        .repos
        .into_iter()
        .map(|(id, r)| RepoRecord {
            path: registry.spaces[&r.space].repo_path(id).display().to_string(),
            id: id.to_string(),
            space: r.space,
            name: r.name,
            aliases: r.aliases,
            url: r.url,
            github_id: r.github_id,
            created_at_ms: r.created_at.timestamp_millis(),
            archived_at_ms: r.archived_at.map(|at| at.timestamp_millis()),
        })
        .collect();
    let workspaces = registry
        .workspaces
        .into_iter()
        .map(|(id, w)| {
            let record = workspace(id, &w, registry.spaces.get(&w.space).and_then(|s| s.kb));
            WorkspaceRecord { automation: automations.contains(&record.id), ..record }
        })
        .collect();
    ProjectsDoc { spaces, repos, workspaces, error: None }
}

/// Each active workspace's folder and those of the worktrees it lists, and whether each is there: what `on_disk` reads.
pub(super) fn folders(registry: &Registry) -> Vec<(PathBuf, bool)> {
    let active = registry.workspaces.values().filter(|w| w.archived_at.is_none() && !w.repos.is_empty());
    let folders = active.flat_map(|w| {
        let worktrees = w.repos.iter().map(|l| w.path.join("worktrees").join(&l.dir));
        std::iter::once(w.path.clone()).chain(worktrees)
    });
    folders
        .map(|folder| {
            let there = folder.is_dir();
            (folder, there)
        })
        .collect()
}

/// An active workspace's worktree whose folder is gone counts as landed, `kb` aside, until `ccm space sync` says so too.
fn on_disk(w: &Workspace, kb: Option<Uuid>) -> Workspace {
    let mut w = w.clone();
    if w.archived_at.is_none() && w.path.is_dir() {
        let worktrees = w.path.join("worktrees");
        let (open, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut w.repos).into_iter().partition(|l| worktrees.join(&l.dir).is_dir());
        w.repos = open;
        gone.iter().for_each(|l| w.record_landed(l.repo, kb));
    }
    w
}

/// A workspace as the registry and its folder say it, which is not whether it is an automation.
pub(in crate::real) fn workspace(id: Uuid, w: &Workspace, kb: Option<Uuid>) -> WorkspaceRecord {
    let w = on_disk(w, kb);
    WorkspaceRecord {
        id: id.to_string(),
        space: w.space,
        kind: w.kind,
        former_paths: w.former_paths.iter().map(|p| p.display().to_string()).collect(),
        name: w.name,
        aliases: w.aliases,
        path: w.path.display().to_string(),
        created_at_ms: w.created_at.timestamp_millis(),
        archived_at_ms: w.archived_at.map(|at| at.timestamp_millis()),
        linked_repo: w.linked_repo.map(|id| id.to_string()),
        automation: false,
        repos: w.repos.into_iter().map(|l| WorkspaceRepo { repo: l.repo.to_string(), dir: l.dir, branch: l.branch }).collect(),
        landed_repos: w.landed_repos.iter().map(Uuid::to_string).collect(),
    }
}

pub(super) fn blockers(todos: Vec<stored::ArchiveBlocker>) -> Vec<ArchiveBlocker> {
    todos
        .into_iter()
        .map(|t| ArchiveBlocker {
            id: t.id,
            title: t.title,
            held: match t.held {
                stored::Held::Scoped => Held::Scoped,
                stored::Held::Claimed { repo, session } => Held::Claimed { repo, session },
            },
        })
        .collect()
}

#[cfg(test)]
mod tests;
