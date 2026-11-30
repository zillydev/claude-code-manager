//! Filesystem queries the frontend polls or previews with: a file's existence, a local image, a folder's branch.

use claude_code_manager_core::session::render::RenderedImage;

/// Cheap existence check — used to poll for a new session's file appearing
/// (claude writes it on the first turn).
#[tauri::command]
pub fn path_exists(path: String) -> bool {
    std::path::Path::new(&path).is_file()
}

/// A local image the transcript names, as base64 for an inline preview.
#[tauri::command]
pub async fn read_image_file(path: String) -> Result<RenderedImage, String> {
    tauri::async_runtime::spawn_blocking(move || claude_code_manager_core::image_file::read_image_file(&path))
        .await
        .map_err(|e| e.to_string())?
}

/// The branch checked out in the repository holding `cwd`, or a 7-char sha for a detached HEAD.
/// Reads `.git/HEAD` rather than spawning git; a worktree's `.git` file points at its own git dir.
fn branch_of(cwd: &std::path::Path) -> Option<String> {
    let dot_git = cwd.ancestors().map(|d| d.join(".git")).find(|p| p.exists())?;
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let target = std::path::Path::new(text.trim().strip_prefix("gitdir:")?.trim());
        dot_git.parent()?.join(target)
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref: refs/heads/") {
        Some(name) => Some(name.to_string()),
        None if head.len() >= 7 && head.chars().all(|c| c.is_ascii_hexdigit()) => Some(head[..7].to_string()),
        None => None,
    }
}

#[tauri::command]
pub fn folder_branch(cwd: String) -> Option<String> {
    branch_of(std::path::Path::new(&cwd))
}

#[cfg(test)]
mod tests {
    use super::branch_of;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("cm-branch-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn folder_branch_reads_a_plain_repos_branch_from_a_subfolder() {
        let root = scratch("plain");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        assert_eq!(branch_of(&root), Some("feature/x".into()));
        assert_eq!(branch_of(&root.join("a/b")), Some("feature/x".into()));
    }

    #[test]
    fn folder_branch_follows_a_worktrees_gitdir_file() {
        let root = scratch("worktree");
        let gitdir = root.join("main/.git/worktrees/w");
        std::fs::create_dir_all(&gitdir).unwrap();
        std::fs::write(gitdir.join("HEAD"), "ref: refs/heads/wt\n").unwrap();
        std::fs::create_dir_all(root.join("w")).unwrap();
        std::fs::write(root.join("w/.git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        assert_eq!(branch_of(&root.join("w")), Some("wt".into()));
        // A relative gitdir resolves against the file's directory.
        std::fs::write(root.join("w/.git"), "gitdir: ../main/.git/worktrees/w\n").unwrap();
        assert_eq!(branch_of(&root.join("w")), Some("wt".into()));
    }

    #[test]
    fn folder_branch_gives_a_short_sha_for_a_detached_head() {
        let root = scratch("detached");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/HEAD"), "0123456789abcdef0123456789abcdef01234567\n").unwrap();
        assert_eq!(branch_of(&root), Some("0123456".into()));
    }

    #[test]
    fn folder_branch_is_none_outside_a_repo() {
        let root = scratch("none");
        assert_eq!(branch_of(&root), None);
    }

}
