use std::collections::{BTreeMap, BTreeSet};

use ccm_domain::backend::projects::{ArchiveBlocker, ProjectsDoc, RepoRecord, SpaceView, WorkspaceKind, WorkspaceRecord, WorkspaceRepo};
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
                    archive_needs: k.settings.archive_needs.clone(),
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
            let record = workspace(id, &w);
            WorkspaceRecord { automation: automations.contains(&record.id), ..record }
        })
        .collect();
    ProjectsDoc { spaces, repos, workspaces, error: None }
}

/// A workspace as the registry alone says it, which is not whether it is an automation.
pub(in crate::real) fn workspace(id: Uuid, w: &Workspace) -> WorkspaceRecord {
    WorkspaceRecord {
        id: id.to_string(),
        space: w.space.clone(),
        kind: w.kind.clone(),
        former_paths: w.former_paths.iter().map(|p| p.display().to_string()).collect(),
        name: w.name.clone(),
        aliases: w.aliases.clone(),
        path: w.path.display().to_string(),
        created_at_ms: w.created_at.timestamp_millis(),
        archived_at_ms: w.archived_at.map(|at| at.timestamp_millis()),
        linked_repo: w.linked_repo.map(|id| id.to_string()),
        automation: false,
        repos: w.repos.iter().map(|l| WorkspaceRepo { repo: l.repo.to_string(), dir: l.dir.clone(), branch: l.branch.clone() }).collect(),
    }
}

pub(super) fn blockers(todos: Vec<stored::ArchiveBlocker>) -> Vec<ArchiveBlocker> {
    todos.into_iter().map(|t| ArchiveBlocker { id: t.id, title: t.title }).collect()
}
