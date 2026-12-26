use ccm_domain::backend::projects::{ArchiveBlocker, ProjectsDoc, RepoRecord, SpaceView, WorkspaceKind, WorkspaceRecord, WorkspaceRepo};
use claude_code_manager_core::registry::{self as stored, Registry};

pub(super) fn doc(registry: Result<Registry, String>) -> ProjectsDoc {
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
        .map(|(id, w)| WorkspaceRecord {
            id: id.to_string(),
            space: w.space,
            kind: w.kind,
            former_paths: w.former_paths.into_iter().map(|p| p.display().to_string()).collect(),
            name: w.name,
            aliases: w.aliases,
            path: w.path.display().to_string(),
            created_at_ms: w.created_at.timestamp_millis(),
            archived_at_ms: w.archived_at.map(|at| at.timestamp_millis()),
            linked_repo: w.linked_repo.map(|id| id.to_string()),
            repos: w.repos.into_iter().map(|l| WorkspaceRepo { repo: l.repo.to_string(), dir: l.dir, branch: l.branch }).collect(),
        })
        .collect();
    ProjectsDoc { spaces, repos, workspaces, error: None }
}

pub(super) fn blockers(todos: Vec<stored::ArchiveBlocker>) -> Vec<ArchiveBlocker> {
    todos.into_iter().map(|t| ArchiveBlocker { id: t.id, title: t.title }).collect()
}
