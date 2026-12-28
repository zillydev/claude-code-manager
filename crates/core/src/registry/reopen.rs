//! Opening a branch that already exists, for `ccm workspace unarchive` and `ccm repo add --branch`.
use super::{
    catalog::main_of,
    copies::{holder, Holder},
    git::{branch, git, predicate, quoted},
    open::{checkout, component, discard_unopened, fetch},
    removal::finish_removals,
    space::directory,
    Link, Repo, Space, Workspace,
};
use anyhow::Result;
use std::path::Path;

/// Fetches `repo`, whose local refs do when `origin` cannot be reached; the warning then.
pub(super) fn fetch_or_warn(main: &Path, repo: &Repo) -> Option<String> {
    let error = fetch(main).err()?;
    Some(format!(
        "{}: origin could not be checked, using local refs: {error:#}",
        repo.name
    ))
}

pub(super) enum Reopened {
    Yes,
    /// No branch to restore. Holds the words that lead to the command for a new one.
    Gone(String),
    /// Only the user can clear the way, so nothing waits for it.
    Blocked(String),
}

/// Opens the existing branch `name` at `link`, from the main copy or from `origin`. The repo's lock is held.
pub(super) fn reopen(space: &Space, w: &Workspace, link: &Link, name: &str) -> Result<Reopened> {
    component(&link.dir)?;
    let main = space.repo_path(link.repo);
    let base = w.path.join("worktrees");
    directory(&base)?;
    let path = base.join(&link.dir);
    let mut occupied = false;
    if path.try_exists()? || path.is_symlink() {
        if main_of(&path).is_ok_and(|p| p == main)
            && branch(&path)?.as_deref() == Some(name)
        {
            return Ok(Reopened::Yes);
        }
        occupied = true;
    }
    git(&main, &["check-ref-format", "--branch", name])?;
    finish_removals(&main);
    discard_unopened(&main)?;
    let local = format!("refs/heads/{name}");
    let remote = format!("refs/remotes/origin/{name}");
    let here = predicate(&main, &["show-ref", "--verify", "--quiet", &local])?;
    if !here && !predicate(&main, &["show-ref", "--verify", "--quiet", &remote])? {
        return Ok(Reopened::Gone(if occupied {
            format!("Move {} away, then run", path.display())
        } else {
            "Run".into()
        }));
    }
    if occupied {
        return Ok(Reopened::Blocked(format!(
            "something else is at {}. Move it away, then",
            path.display()
        )));
    }
    if let Some(Holder { path: other, busy }) = holder(&main, &local)? {
        let at = quoted(main.display());
        return Ok(Reopened::Blocked(if other == main {
            format!("the main copy has it checked out. Finish any rebase or bisect there, switch it back with git -C {at} switch and the default branch, then")
        } else if other.is_dir() {
            let first = if busy {
                "Finish the rebase or bisect there. To move the branch here"
            } else {
                "To move it here"
            };
            format!(
                "it is in use at {}. {first}, remove that checkout, then",
                other.display()
            )
        } else {
            format!(
                "git expects it at {}, which is missing. If that folder is gone for good, use git -C {at} worktree prune, then",
                other.display()
            )
        }));
    }
    if here {
        checkout(&main, &path, "", &[], name)?;
    } else {
        checkout(&main, &path, "", &["--track", "-b", name], &remote)?;
    }
    Ok(Reopened::Yes)
}
