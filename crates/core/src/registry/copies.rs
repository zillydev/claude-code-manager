use super::{
    catalog::main_of,
    git::{branch, clean, git, predicate, quoted, text},
    open::component,
    removal::{finish_removals, remove_checkout},
    Link, Registry, RegistryStore, Space, Workspace,
};
use anyhow::{ensure, Context, Result};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// The entries of `worktrees/` or `read/` by name, without what Finder leaves there.
pub(super) fn entries(base: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = vec![];
    for entry in fs::read_dir(base)? {
        let entry = entry?;
        if entry.file_name() != ".DS_Store" || !entry.file_type()?.is_file() {
            paths.push(entry.path());
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

pub(super) fn safe(path: &Path) -> Result<()> {
    saved(path)?;
    let refs = git(
        path,
        &[
            "for-each-ref",
            "--contains=HEAD",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    ensure!(
        !refs.is_empty(),
        "unreferenced commits in {}. Create a branch before removing this checkout",
        path.display()
    );
    Ok(())
}

pub(super) fn saved(path: &Path) -> Result<()> {
    protect_env(path)?;
    clean(path)?;
    protect_hidden(path)?;
    check_modules(path)
}

// `git status` never reports these files, so only their content tells whether they were edited.
fn protect_hidden(path: &Path) -> Result<()> {
    let list = super::git::command(path, &["ls-files", "-v", "--stage", "-z"])?;
    if !list.status.success() {
        return super::git::checked(list, "listing tracked files").map(drop);
    }
    let mut files = Vec::new();
    for entry in list.stdout.split(|&b| b == 0) {
        if !entry
            .first()
            .is_some_and(|tag| *tag == b'S' || tag.is_ascii_lowercase())
        {
            continue;
        }
        let entry = std::str::from_utf8(entry).context("git path is not UTF-8")?;
        let (stage, file) = entry.split_once('\t').context("unexpected git ls-files")?;
        let mut fields = stage.split(' ').skip(1);
        let (Some(mode), Some(oid)) = (fields.next(), fields.next()) else {
            anyhow::bail!("unexpected git ls-files");
        };
        let full = path.join(file);
        if full.symlink_metadata().is_err() {
            continue;
        }
        let same = match mode {
            // Git stores a link as its target's path and a submodule as its commit.
            "120000" => {
                let target = git(path, &["cat-file", "blob", oid])?;
                fs::read_link(&full).is_ok_and(|p| p.as_os_str() == target.as_str())
            }
            "160000" => {
                !full.join(".git").exists()
                    || git(&full, &["rev-parse", "HEAD"]).is_ok_and(|h| h == oid)
            }
            _ => git(path, &["hash-object", "--", file]).is_ok_and(|h| h == oid),
        };
        if !same {
            files.push(quoted(file));
        }
    }
    ensure!(
        files.is_empty(),
        "edits that git status does not show in {}. Show them with git -C {} update-index --no-skip-worktree --no-assume-unchanged -- {}",
        path.display(),
        quoted(path.display()),
        files.join(" ")
    );
    Ok(())
}

fn protect_env(path: &Path) -> Result<()> {
    let files = env_files(path, &[])?;
    ensure!(
        files.is_empty(),
        "Move these ignored files to the workspace's scratch/ or delete them before removing {}:\n{}",
        path.display(),
        files.join("\n")
    );
    Ok(())
}

/// The ignored `.env` files that deleting `path` would lose. `at` holds git's options for finding its repository.
pub(super) fn env_files(path: &Path, at: &[&str]) -> Result<Vec<String>> {
    // Matching mode collapses ignored directories. NUL separators keep names with spaces and newlines intact.
    let args = [
        at,
        &[
            "status",
            "--porcelain",
            "-z",
            "--ignored=matching",
            "--untracked-files=normal",
            "--ignore-submodules=all",
        ],
    ]
    .concat();
    let status = super::git::command(path, &args)?;
    if !status.status.success() {
        super::git::checked(status, "checking ignored files")?;
        return Ok(vec![]);
    }
    let mut files = Vec::new();
    for entry in status.stdout.split(|&b| b == 0) {
        let Some(file) = entry.strip_prefix(b"!! ") else {
            continue;
        };
        let name = file.rsplit(|&b| b == b'/').next().unwrap_or_default();
        if name != b".env" && !name.starts_with(b".env.") {
            continue;
        }
        let file = Path::new(std::ffi::OsStr::from_bytes(file));
        if matches!(
            name,
            b".env.example" | b".env.sample" | b".env.template" | b".env.dist"
        ) && tracked_copy(path, at, file)?
        {
            continue;
        }
        files.push(file.display().to_string());
    }
    Ok(files)
}

fn tracked_copy(path: &Path, at: &[&str], file: &Path) -> Result<bool> {
    if !path.join(file).symlink_metadata()?.is_file() {
        return Ok(false);
    }
    let hash = ["hash-object", "--no-filters", "--", text(file)?];
    let oid = git(path, &[at, &hash].concat())?;
    let list = ["ls-files", "--format=%(objectmode) %(objectname)"];
    let tracked = git(path, &[at, &list].concat())?;
    Ok(tracked.lines().any(|s| {
        s.split_once(' ')
            .is_some_and(|(mode, id)| mode.starts_with("100") && id == oid)
    }))
}

// Removing a linked checkout also removes its private submodule repositories, including deinitialized ones.
fn check_modules(path: &Path) -> Result<()> {
    let admin = PathBuf::from(git(path, &["rev-parse", "--absolute-git-dir"])?);
    let modules = admin.join("modules");
    if !modules.try_exists()? && !path.join(".gitmodules").exists() {
        return Ok(());
    }
    if path.join(".gitmodules").is_file() {
        let modules = git(
            path,
            &[
                "submodule",
                "foreach",
                "--quiet",
                "--recursive",
                r#"dirty=$(git status --porcelain --untracked-files=all --ignore-submodules=none) && test -z "$dirty" && unpublished=$(git rev-list -1 HEAD --all --not --remotes) && test -z "$unpublished" || { echo "uncommitted or unpublished submodule work in $displaypath" >&2; exit 1; }; printf '%s\0' "$displaypath""#,
            ],
        )?;
        for module in modules.split_terminator('\0') {
            let module = path.join(module);
            protect_env(&module)?;
            protect_hidden(&module)?;
        }
    }
    let mut pending = vec![];
    if modules.try_exists()? {
        pending.push(modules);
    }
    while let Some(dir) = pending.pop() {
        if dir.join("HEAD").is_file() {
            let flag = format!("--git-dir={}", text(&dir)?);
            let unpublished = git(
                path,
                &[
                    &flag,
                    "rev-list",
                    "-1",
                    "HEAD",
                    "--all",
                    "--not",
                    "--remotes",
                ],
            )?;
            ensure!(
                unpublished.is_empty(),
                "unpublished submodule commit {unpublished} in {}",
                dir.display()
            );
            if dir.join("modules").try_exists()? {
                pending.push(dir.join("modules"));
            }
        } else {
            for e in fs::read_dir(dir)? {
                let e = e?;
                ensure!(
                    e.file_type()?.is_dir(),
                    "inspect submodule metadata in {}",
                    e.path().display()
                );
                pending.push(e.path());
            }
        }
    }
    Ok(())
}

#[derive(Debug)]
pub(super) struct Copy {
    pub repo: Uuid,
    pub path: PathBuf,
    pub dir: String,
    pub read: bool,
}

impl Copy {
    pub fn inspect(w: &Workspace, reg: &Registry, path: PathBuf, read: bool) -> Result<Self> {
        let main = main_of(&path)?;
        let repo = reg
            .repos
            .iter()
            .find(|(id, r)| r.space == w.space && reg.spaces[&w.space].repo_path(**id) == main)
            .context("worktree is not from a registered main copy in this space")?
            .0;
        let dir = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("invalid directory")?
            .into();
        Ok(Self {
            repo: *repo,
            path,
            dir,
            read,
        })
    }

    /// Answers why files are left when only deleting them failed.
    pub fn remove(&self, space: &Space, id: Uuid) -> Result<Option<String>> {
        let main = space.repo_path(self.repo);
        ensure!(main_of(&self.path)? == main, "worktree changed");
        safe(&self.path)?;
        let name = branch(&self.path)?;
        let left = remove_checkout(&main, &self.path)?;
        delete_unused(&main, id, &self.dir, name.as_deref())?;
        Ok(left)
    }
}

pub(super) fn delete_unused(main: &Path, id: Uuid, dir: &str, name: Option<&str>) -> Result<()> {
    let Some(name) = name.filter(|n| *n == id.to_string() || *n == format!("{id}-{dir}")) else {
        return Ok(());
    };
    let reference = format!("refs/heads/{name}");
    if !predicate(main, &["show-ref", "--verify", "--quiet", &reference])? {
        return Ok(());
    }
    let tip = git(main, &["rev-parse", "--verify", &reference])?;
    let others = git(
        main,
        &[
            "for-each-ref",
            "--contains",
            &tip,
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    if others.lines().any(|s| s != reference) && !reflog_has_unique_work(main, &reference, &tip)? {
        delete_branch(main, &reference, &tip)?;
    }
    Ok(())
}

fn reflog_has_unique_work(main: &Path, reference: &str, tip: &str) -> Result<bool> {
    let log = git(main, &["reflog", "show", "--format=%H", reference])?;
    let commits: Vec<_> = log.lines().filter(|oid| *oid != tip).collect();
    // Bound argv for long reflogs. A detached worktree's HEAD is not a durable ref.
    for batch in commits.chunks(512) {
        let mut args = vec!["rev-list", "--max-count=1"];
        args.extend_from_slice(batch);
        args.extend(["--not", "--glob=refs/*"]);
        if !git(main, &args)?.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A checkout that keeps a branch from being opened or deleted.
pub(super) struct Holder {
    pub path: PathBuf,
    /// A rebase or bisect there returns to the branch when it ends.
    pub busy: bool,
}

pub(super) fn holder(main: &Path, reference: &str) -> Result<Option<Holder>> {
    let list = git(main, &["worktree", "list", "--porcelain"])?;
    let mut path = "";
    for line in list.lines() {
        if let Some(value) = line.strip_prefix("worktree ") {
            path = value;
        } else if line.strip_prefix("branch ") == Some(reference) {
            return Ok(Some(Holder {
                path: path.into(),
                busy: false,
            }));
        }
    }
    let short = reference.strip_prefix("refs/heads/").unwrap_or(reference);
    let git_dir = main.join(".git");
    let mut records = vec![git_dir.clone()];
    for entry in fs::read_dir(git_dir.join("worktrees"))
        .into_iter()
        .flatten()
    {
        records.push(entry?.path());
    }
    for record in records {
        let holds = [
            "rebase-merge/head-name",
            "rebase-apply/head-name",
            "rebase-merge/update-refs",
            "BISECT_START",
        ]
        .iter()
        .any(|file| {
            fs::read_to_string(record.join(file))
                .is_ok_and(|s| s.lines().any(|l| l == reference || l == short))
        });
        if holds {
            let path = fs::read_to_string(record.join("gitdir"))
                .ok()
                .and_then(|s| Some(record.join(s.trim_end()).parent()?.to_owned()))
                .unwrap_or_else(|| main.to_owned());
            return Ok(Some(Holder { path, busy: true }));
        }
    }
    Ok(None)
}

pub(super) fn delete_branch(main: &Path, reference: &str, tip: &str) -> Result<()> {
    if let Some(other) = holder(main, reference)? {
        anyhow::bail!("{reference} is in use at {}", other.path.display());
    }
    git(main, &["update-ref", "-d", reference, tip])?;
    Ok(())
}

impl RegistryStore {
    pub(super) fn worktree(&self, id: Uuid, dir: &str) -> Result<(Workspace, Space, Copy)> {
        component(dir)?;
        let reg = self.load()?;
        let w = reg.workspaces.get(&id).context("unknown workspace")?;
        w.active()?;
        let path = w.path.join("worktrees").join(dir);
        let copy = Copy::inspect(w, &reg, path.clone(), false)
            .with_context(|| format!("inspect {} with git worktree list", path.display()))?;
        Ok((w.clone(), reg.spaces[&w.space].clone(), copy))
    }

    /// Answers what still needs attention after the repo is removed.
    pub fn remove_repo(&self, id: Uuid, dir: &str) -> Result<Vec<String>> {
        let (_, s) = self.location(id)?;
        let _workspace = s.lock_workspace(id, Some("rm"))?;
        component(dir)?;
        let (w, _) = self.location(id)?;
        w.active()?;
        let journal = s.root.join("w").join(format!("{id}.rm.json"));
        let path = w.path.join("worktrees").join(dir);
        let pending: Option<Link> = if journal.try_exists()? {
            Some(serde_json::from_slice(&fs::read(&journal)?)?)
        } else {
            None
        };
        let copy = if path.try_exists()? || path.is_symlink() {
            Some(self.worktree(id, dir)?.2)
        } else {
            None
        };
        let repo = if let Some(link) = &pending {
            ensure!(link.dir == dir, "retry ccm repo rm {} first", link.dir);
            link.repo
        } else if let Some(c) = &copy {
            c.repo
        } else {
            w.repos
                .iter()
                .find(|l| l.dir == dir)
                .with_context(|| format!("no worktree or link for {dir}"))?
                .repo
        };
        let _lock = s.lock_repos([repo])?;
        let mut left = None;
        if let Some(c) = copy {
            ensure!(repo == c.repo, "worktree replaced during removal");
            safe(&path)?;
            let current = branch(&path)?;
            if let Some(link) = pending {
                ensure!(link.branch == current, "branch changed during removal");
            }
            crate::store::json_file::save(
                &journal,
                &Link {
                    repo,
                    dir: dir.into(),
                    branch: current,
                },
            )?;
            match c.remove(&s, id) {
                Ok(files) => left = files,
                Err(e) => {
                    if path.try_exists()? {
                        fs::remove_file(&journal)?;
                    }
                    return Err(e);
                }
            }
        } else if let Some(link) = pending {
            left = finish_removals(&s.repo_path(repo))
                .into_iter()
                .find(|l| l.origin == path)
                .map(|l| l.why);
            delete_unused(&s.repo_path(repo), id, dir, link.branch.as_deref())?;
        }
        self.update(|reg, _| {
            let w = reg.workspaces.get_mut(&id).context("unknown workspace")?;
            w.repos.retain(|l| l.dir != dir);
            Ok(())
        })?;
        if journal.try_exists()? {
            fs::remove_file(journal)?;
        }
        Ok(left.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_sorted_whatever_order_the_folder_lists_them_in() {
        let dir = tempfile::tempdir().unwrap();
        let mut made: Vec<_> = (0..16)
            .map(|n| dir.path().join(format!("{:02}", n * 7 % 16)))
            .collect();
        for path in &made {
            fs::create_dir(path).unwrap();
        }
        fs::write(dir.path().join(".DS_Store"), "").unwrap();
        made.sort();
        assert_eq!(entries(dir.path()).unwrap(), made);
    }
}
