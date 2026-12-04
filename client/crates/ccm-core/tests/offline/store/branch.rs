//! `store::branch_of`: a folder's branch from `.git/HEAD`, from a subfolder, through a worktree's `.git` file (absolute
//! and relative), a detached HEAD's short sha, and none outside a repository (the Tauri app's `folder_branch` cases).

use std::path::Path;

use ccm_core::store::branch_of;

fn put(path: &Path, text: &str) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{e}"));
    }
    std::fs::write(path, text).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn a_plain_repos_branch_reads_from_any_subfolder() {
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    put(&root.path().join(".git/HEAD"), "ref: refs/heads/feature/x\n");
    std::fs::create_dir_all(root.path().join("a/b")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(branch_of(root.path()), Some("feature/x".into()));
    assert_eq!(branch_of(&root.path().join("a/b")), Some("feature/x".into()));
}

#[test]
fn a_worktrees_gitdir_file_is_followed_absolute_or_relative() {
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let gitdir = root.path().join("main/.git/worktrees/w");
    put(&gitdir.join("HEAD"), "ref: refs/heads/wt\n");
    put(&root.path().join("w/.git"), &format!("gitdir: {}\n", gitdir.display()));
    assert_eq!(branch_of(&root.path().join("w")), Some("wt".into()));
    put(&root.path().join("w/.git"), "gitdir: ../main/.git/worktrees/w\n");
    assert_eq!(branch_of(&root.path().join("w")), Some("wt".into()));
}

#[test]
fn a_detached_head_is_its_short_sha_and_no_repo_is_none() {
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    put(&root.path().join("repo/.git/HEAD"), "0123456789abcdef0123456789abcdef01234567\n");
    assert_eq!(branch_of(&root.path().join("repo")), Some("0123456".into()));
    put(&root.path().join("odd/.git/HEAD"), "garbage\n");
    assert_eq!(branch_of(&root.path().join("odd")), None);
    // The temp volume's folders are in no repository.
    std::fs::create_dir_all(root.path().join("plain")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(branch_of(&root.path().join("plain")), None);
}
