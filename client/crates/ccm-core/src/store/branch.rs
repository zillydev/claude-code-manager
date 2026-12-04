//! The git branch a folder is on, for the start screen: read from `.git/HEAD` rather than by running git (a worktree's
//! `.git` file points at its own git dir), as the Tauri app's `folder_branch` reads it.

use std::path::Path;

/// The branch checked out in the repository holding `cwd`, a 7-character sha for a detached HEAD, or none outside a
/// repository.
pub fn branch_of(cwd: &Path) -> Option<String> {
    let dot_git = cwd.ancestors().map(|d| d.join(".git")).find(|p| p.exists())?;
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let target = Path::new(text.trim().strip_prefix("gitdir:")?.trim());
        dot_git.parent()?.join(target)
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref: refs/heads/") {
        Some(name) => Some(name.to_owned()),
        None if head.len() >= 7 && head.chars().all(|c| c.is_ascii_hexdigit()) => Some(head[..7].to_owned()),
        None => None,
    }
}
