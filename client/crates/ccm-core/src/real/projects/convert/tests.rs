use std::path::Path;

use claude_code_manager_core::registry::Link;

use super::*;

const NAMES: [&str; 3] = ["app", "web", "kb"];

/// A workspace at `path` that lists a worktree of each of `NAMES`, and their ids.
fn listed(path: &Path) -> (Workspace, [Uuid; 3]) {
    let ids = [1, 2, 3].map(Uuid::from_u128);
    let links = NAMES.iter().zip(ids).map(|(dir, repo)| Link { repo, dir: (*dir).into(), branch: None });
    let w = Workspace {
        former_paths: vec![],
        kind: "sample".into(),
        space: "dev".into(),
        path: path.into(),
        name: "One".into(),
        aliases: vec![],
        created_at: Default::default(),
        archived_at: None,
        linked_repo: None,
        repos: links.collect(),
        landed_repos: vec![],
        creation: None,
    };
    (w, ids)
}

fn seen(w: &Workspace, kb: Uuid) -> (Vec<String>, Vec<String>) {
    let record = workspace(Uuid::nil(), w, Some(kb));
    (record.repos.into_iter().map(|r| r.dir).collect(), record.landed_repos)
}

#[test]
fn an_active_workspaces_missing_worktree_counts_as_landed_but_for_the_knowledge_base() {
    let dir = tempfile::tempdir().unwrap();
    let (mut w, [app, web, kb]) = listed(dir.path());
    std::fs::create_dir_all(dir.path().join("worktrees/app")).unwrap();
    assert_eq!(seen(&w, kb), (vec!["app".into()], vec![web.to_string()]));
    w.landed_repos = vec![web, app];
    assert_eq!(seen(&w, kb), (vec!["app".into()], vec![web.to_string(), app.to_string()]), "each once");
}

#[test]
fn an_archived_workspace_and_one_whose_folder_is_away_keep_what_the_registry_says() {
    let dir = tempfile::tempdir().unwrap();
    let all = || NAMES.map(str::to_owned).to_vec();
    let (mut archived, [.., kb]) = listed(dir.path());
    archived.archived_at = Some(Default::default());
    assert_eq!(seen(&archived, kb), (all(), vec![]));
    let (away, [.., kb]) = listed(&dir.path().join("away"));
    assert_eq!(seen(&away, kb), (all(), vec![]));
}
