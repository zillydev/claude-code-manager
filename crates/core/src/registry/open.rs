use super::{
    catalog::main_of,
    git::{self, git, predicate, text},
    reopen::{fetch_or_warn, reopen, Reopened},
    space::directory,
    sync::out_of_date,
    Link, RegistryStore, Repo, Space, Workspace,
};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct Opened {
    pub repo: Uuid,
    pub path: PathBuf,
    pub branch: Option<String>,
    pub sha: String,
    pub warnings: Vec<String>,
}

pub(super) fn component(dir: &str) -> Result<()> {
    ensure!(
        !matches!(dir, "" | "." | ".." | ".git")
            && !dir.contains('/')
            && !dir.chars().any(char::is_control),
        "invalid worktree directory {dir:?}"
    );
    Ok(())
}

fn check_open(w: &Workspace, main: &Path, cwd: &Path) -> Result<()> {
    if let Some(hint) = w.edit_hint(main, cwd) {
        anyhow::bail!("Repo already open. {hint}\nUse --as <dir> for another checkout.");
    }
    Ok(())
}

fn available(path: &Path, main: &Path, w: &Workspace, cwd: &Path) -> Result<()> {
    if main_of(path).as_deref().ok() == Some(main) {
        check_open(w, main, cwd)?;
    }
    ensure!(
        !path.try_exists()? && !path.is_symlink(),
        "{} already exists. Inspect it or use --as <dir>",
        path.display()
    );
    Ok(())
}

pub(super) fn fetch(main: &Path) -> Result<()> {
    git::transfer(
        main,
        &["fetch", "--prune", "--no-recurse-submodules", "origin"],
    )?;
    Ok(())
}

pub(super) fn default_branch(main: &Path) -> Result<String> {
    git(main, &["remote", "set-head", "origin", "--auto"])?;
    let name = git(main, &["symbolic-ref", "refs/remotes/origin/HEAD"])
        .context("missing default branch, run git remote set-head origin --auto")?;
    Ok(name
        .strip_prefix("refs/remotes/origin/")
        .context("invalid origin HEAD")?
        .into())
}

/// Deletes unfinished clones, which nobody has worked in. The repo's lock is held.
fn discard_clones(main: &Path) {
    let (Some(base), Some(name)) = (main.parent(), main.file_name()) else {
        return;
    };
    let prefix = format!("{}.clone-", name.to_string_lossy());
    for entry in fs::read_dir(base).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let stage = name.to_str().and_then(|s| s.strip_prefix(&prefix));
        if stage.is_some_and(|id| Uuid::parse_str(id).is_ok()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn opening(main: &Path) -> PathBuf {
    main.with_added_extension("opening")
}

/// Removes checkouts left half made, with the branches made for them. The repo's lock is held.
pub(super) fn discard_unopened(main: &Path) -> Result<()> {
    let base = opening(main);
    for entry in fs::read_dir(&base).into_iter().flatten() {
        let note = entry?.path();
        if note.extension().is_some_and(|e| e == "branch") {
            discard_stage(main, &note.with_extension(""))?;
        }
    }
    let _ = fs::remove_file(base.join(".DS_Store"));
    let _ = fs::remove_dir(base);
    Ok(())
}

pub(super) fn discard_stage(main: &Path, stage: &Path) -> Result<()> {
    super::removal::discard_checkout(main, stage)?;
    let note = stage.with_added_extension("branch");
    let name = fs::read_to_string(&note)?;
    if let Some(id) = name.get(..36).and_then(|id| Uuid::parse_str(id).ok()) {
        let dir = name.get(37..).unwrap_or_default();
        // Killed right after the move, the finished checkout has it open.
        if super::copies::holder(main, &format!("refs/heads/{name}"))?.is_none() {
            super::copies::delete_unused(main, id, dir, Some(&name))?;
        }
    }
    fs::remove_file(note)?;
    let _ = fs::remove_dir(opening(main));
    Ok(())
}

/// Makes a private checkout. A killed `ccm` can leave git still writing one, so each has a folder of its own, and the
/// branch is noted first because git leaves it behind when it fails.
pub(super) fn stage(main: &Path, new_branch: &str, how: &[&str], from: &str) -> Result<PathBuf> {
    discard_unopened(main)?;
    let base = opening(main);
    directory(&base)?;
    let stage = base.join(Uuid::now_v7().to_string());
    fs::write(stage.with_added_extension("branch"), new_branch)?;
    let mut args = vec!["-c", "core.hooksPath=/dev/null", "worktree", "add"];
    args.extend(how);
    args.extend(["--", text(&stage)?, from]);
    if let Err(e) = git::transfer(main, &args) {
        let _ = discard_stage(main, &stage);
        return Err(e);
    }
    Ok(stage)
}

/// Opens a checkout at `path` only once it is complete: git names its branch before it writes any file.
pub(super) fn checkout(
    main: &Path,
    path: &Path,
    new_branch: &str,
    how: &[&str],
    from: &str,
) -> Result<()> {
    let opened = stage(main, new_branch, how, from).and_then(|stage| {
        let moved = git(
            main,
            &["worktree", "move", "--", text(&stage)?, text(path)?],
        );
        if let Err(e) = moved {
            let _ = discard_stage(main, &stage);
            return Err(e);
        }
        fs::remove_file(stage.with_added_extension("branch"))?;
        let _ = fs::remove_dir(opening(main));
        Ok(())
    });
    opened.with_context(|| format!("opening {}", path.display()))
}

/// Makes sure `repo` has a usable main copy, cloning it if needed.
fn main_copy(main: &Path, repo: &Repo) -> Result<()> {
    ensure!(
        repo.archived_at.is_none(),
        "{} is archived. Run ccm repo unarchive {}",
        repo.name,
        repo.name
    );
    discard_clones(main);
    if !main.try_exists()? {
        // A killed ccm can leave git still writing, so a retry never reuses its folder.
        let stage = main.with_added_extension(format!("clone-{}", Uuid::now_v7()));
        fs::create_dir(&stage)?;
        if let Err(e) =
            git::clone(&repo.url, &stage, main, false).and_then(|_| Ok(fs::rename(&stage, main)?))
        {
            fs::remove_dir_all(&stage)
                .with_context(|| format!("{e:#}; inspect {}", stage.display()))?;
            return Err(e);
        }
    }
    ensure!(
        main.canonicalize()? == main && main.join(".git").is_dir(),
        "invalid main copy {}",
        main.display()
    );
    // Opening never depends on old files going away, and `space doctor` reports those that stay.
    super::removal::finish_removals(main);
    discard_unopened(main)
}

fn prepare(main: &Path, repo: &Repo) -> Result<String> {
    main_copy(main, repo)?;
    fetch(main)?;
    let default = default_branch(main)?;
    git(
        main,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/remotes/origin/{default}^{{commit}}"),
        ],
    )
}

impl Workspace {
    pub(super) fn link(&mut self, id: Uuid, dir: &str) {
        self.repos.retain(|l| l.dir != dir);
        self.repos.push(Link {
            repo: id,
            dir: dir.into(),
            branch: None,
        });
    }

    /// Keeps `repo` as one this workspace is done with. The knowledge base is never one.
    pub fn record_landed(&mut self, repo: Uuid, kb: Option<Uuid>) {
        if Some(repo) != kb && !self.landed_repos.contains(&repo) {
            self.landed_repos.push(repo);
        }
    }

    /// The entries of `repos` with nothing to open or restore: gone from disk, or archived without a branch.
    pub(super) fn stale_links(&self) -> Result<Vec<&Link>> {
        // With its folder missing, nothing tells what a backup would bring back.
        if !self.in_place() {
            return Ok(vec![]);
        }
        if self.archived_at.is_some() {
            return Ok(self.repos.iter().filter(|l| l.branch.is_none()).collect());
        }
        let worktrees = self.path.join("worktrees");
        // Through a redirected folder, a worktree that only moved would look gone.
        match worktrees.symlink_metadata() {
            Ok(meta) if meta.is_symlink() => return Ok(vec![]),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => (),
        }
        let mut stale = vec![];
        for link in &self.repos {
            if !worktrees.join(&link.dir).try_exists()? {
                stale.push(link);
            }
        }
        Ok(stale)
    }

    /// Whether its folder is on disk where the registry says, and no link leads there.
    pub(super) fn in_place(&self) -> bool {
        self.path.canonicalize().ok().as_deref() == Some(self.path.as_path()) && self.path.is_dir()
    }

    pub(super) fn active(&self) -> Result<()> {
        ensure!(
            self.archived_at.is_none(),
            "workspace is archived, run ccm workspace unarchive {}",
            self.path.display()
        );
        ensure!(
            self.path.canonicalize()? == self.path,
            "invalid workspace path"
        );
        Ok(())
    }
}

fn add(
    main: &Path,
    workspace: &Workspace,
    cwd: &Path,
    repo: Uuid,
    dir: &str,
    branch: String,
    sha: String,
) -> Result<Opened> {
    let base = workspace.path.join("worktrees");
    directory(&base)?;
    let path = base.join(dir);
    available(&path, main, workspace, cwd)?;
    git(main, &["check-ref-format", "--branch", &branch])?;
    let reference = format!("refs/heads/{branch}");
    if predicate(main, &["show-ref", "--verify", "--quiet", &reference])? {
        check_open(workspace, main, cwd)?;
        anyhow::bail!("branch {branch} exists. Inspect git worktree list, reuse it manually or use --as <dir>");
    }
    checkout(main, &path, &branch, &["-b", &branch], &sha)?;
    Ok(Opened {
        repo,
        path,
        branch: Some(branch),
        sha,
        warnings: vec![],
    })
}

/// Opens the branch `name`, which `ccm` made or a user did, at `dir`.
fn add_branch(
    space: &Space,
    w: &Workspace,
    (id, repo): (Uuid, &Repo),
    dir: &str,
    name: &str,
) -> Result<Opened> {
    let main = space.repo_path(id);
    main_copy(&main, repo)?;
    let warnings = fetch_or_warn(&main, repo).into_iter().collect();
    let link = Link {
        repo: id,
        dir: dir.into(),
        branch: Some(name.into()),
    };
    match reopen(space, w, &link, name)? {
        Reopened::Yes => (),
        Reopened::Gone(_) => anyhow::bail!(
            "{} has no branch {name}, here or on origin. Leave out --branch to start a new one",
            repo.name
        ),
        Reopened::Blocked(why) => {
            anyhow::bail!("branch {name} was not opened: {why} run this command again")
        }
    }
    let path = w.path.join("worktrees").join(dir);
    Ok(Opened {
        repo: id,
        sha: git(&path, &["rev-parse", "HEAD"])?,
        path,
        branch: link.branch,
        warnings,
    })
}

/// What `RegistryStore::open` opens of a repo.
#[derive(Clone, Copy)]
enum What<'a> {
    Snapshot,
    NewBranch,
    Branch(&'a str),
}

fn read(main: &Path, w: &Workspace, id: Uuid, name: &str, sha: String) -> Result<Opened> {
    let short = git(main, &["rev-parse", "--short", &sha])?;
    let base = w.path.join("read");
    directory(&base)?;
    let plain = base.join(format!("{name}@{short}"));
    let distinct = base.join(format!("{name}@{short}-{id}"));
    let path = if plain.try_exists()? {
        if main_of(&plain)? == main {
            plain
        } else {
            distinct
        }
    } else if distinct.try_exists()? {
        distinct
    } else {
        plain
    };
    if path.try_exists()? {
        ensure!(
            main_of(&path)? == main
                && git::branch(&path)?.is_none()
                && git(&path, &["rev-parse", "HEAD"])? == sha,
            "unexpected checkout in {}",
            path.display()
        );
    } else {
        checkout(main, &path, "", &["--detach"], &sha)?;
    }
    Ok(Opened {
        repo: id,
        path,
        branch: None,
        sha,
        warnings: vec![],
    })
}

impl RegistryStore {
    pub(super) fn location(&self, id: Uuid) -> Result<(Workspace, Space)> {
        let reg = self.load()?;
        let w = reg.workspaces.get(&id).context("unknown workspace")?;
        Ok((w.clone(), reg.spaces[&w.space].clone()))
    }

    pub fn add_repo(&self, id: Uuid, query: &str, dir: Option<&str>) -> Result<Opened> {
        self.open(id, query, dir, What::NewBranch, None)
    }
    pub fn add_repo_from(
        &self,
        id: Uuid,
        query: &str,
        dir: Option<&str>,
        cwd: &Path,
    ) -> Result<Opened> {
        self.open(id, query, dir, What::NewBranch, Some(cwd))
    }
    /// Opens a branch that already exists, in the main copy or on `origin`.
    pub fn add_repo_branch(
        &self,
        id: Uuid,
        query: &str,
        dir: Option<&str>,
        branch: &str,
    ) -> Result<Opened> {
        self.open(id, query, dir, What::Branch(branch), None)
    }
    pub fn read_repo(&self, id: Uuid, query: &str) -> Result<Opened> {
        self.open(id, query, None, What::Snapshot, None)
    }
    fn open(
        &self,
        id: Uuid,
        query: &str,
        custom: Option<&str>,
        what: What<'_>,
        cwd: Option<&Path>,
    ) -> Result<Opened> {
        let (w, space) = self.location(id)?;
        w.active()?;
        let repo = self.repo_id(&w.space, query)?;
        let _workspace = space.lock_workspace(id, None)?;
        let _locks = space.lock_repos([repo])?;
        let reg = self.load()?;
        let w = reg.workspaces.get(&id).context("unknown workspace")?;
        w.active()?;
        let r = reg.repos.get(&repo).context("unknown repo")?;
        let main = space.repo_path(repo);
        let dir = custom.unwrap_or(space.checkout_dir(repo, r));
        component(dir)?;
        let cwd = cwd.unwrap_or(&w.path);
        let path = w.path.join("worktrees").join(dir);
        let vacant = !path.try_exists()?;
        let mut opened = match what {
            What::Snapshot => {
                let sha = prepare(&main, r)?;
                let mut opened = read(&main, w, repo, dir, sha)?;
                let stale = self.refresh_repo_rules(id, w).err();
                opened.warnings.extend(stale.map(|e| out_of_date(&e)));
                return Ok(opened);
            }
            What::NewBranch => {
                available(&path, &main, w, cwd)?;
                let sha = prepare(&main, r)?;
                let branch = custom.map_or_else(|| id.to_string(), |_| format!("{id}-{dir}"));
                add(&main, w, cwd, repo, dir, branch, sha)?
            }
            What::Branch(name) => add_branch(&space, w, (repo, r), dir, name)?,
        };
        self.update(|reg, _| {
            let w = reg.workspaces.get_mut(&id).context("unknown workspace")?;
            // An entry this one replaces is work the workspace is done with, unless it is the same open worktree.
            let replaced = |l: &&Link| l.dir == dir && (vacant || l.repo != repo);
            let old = w.repos.iter().find(replaced);
            if let Some(old) = old.map(|l| l.repo) {
                w.record_landed(old, reg.spaces[&w.space].kb);
            }
            w.link(repo, dir);
            Ok(())
        }).with_context(|| {
            let path=opened.path.display();
            format!("worktree exists at {path}. Run ccm repo rm {dir} to remove it or archive the workspace to record it")
        })?;
        drop(_locks);
        drop(_workspace);
        opened.warnings.extend(self.refresh_warning(id));
        Ok(opened)
    }

    pub fn create_with_repo(&self, key: &str, query: &str) -> Result<(Uuid, Workspace)> {
        self.create_kind_with_repo(key, query, None)
    }

    pub fn create_kind_with_repo(
        &self,
        key: &str,
        query: &str,
        kind: Option<&str>,
    ) -> Result<(Uuid, Workspace)> {
        self.create_named_with_repo(key, query, "", &[], kind)
    }

    /// Open and link the first checkout. Ordinary workspaces can also open the kb unlinked.
    pub fn create_named_with_repo(
        &self,
        key: &str,
        query: &str,
        name: &str,
        aliases: &[String],
        kind: Option<&str>,
    ) -> Result<(Uuid, Workspace)> {
        self.create_selected(key, Some(query), name, aliases, kind, false)
    }

    pub(super) fn create_selected(
        &self,
        key: &str,
        query: Option<&str>,
        name: &str,
        aliases: &[String],
        kind: Option<&str>,
        init: bool,
    ) -> Result<(Uuid, Workspace)> {
        let snapshot = self.load()?;
        snapshot.new_labels(key, name, aliases)?;
        let space = snapshot.spaces.get(key).context("unknown space")?;
        if let Some(kind) = kind {
            space.kind(kind)?;
        }
        let repo = query.map(|q| self.repo_id(key, q)).transpose()?;
        // A clone or fetch must not hold the harness lock needed for every workspace.
        let prepared = if let Some(repo) = repo {
            space.creation(key, kind, Some(repo), init)?;
            let main = space.repo_path(repo);
            let _lock = space.lock_repos([repo])?;
            let reg = self.load()?;
            let sha = prepare(&main, reg.repos.get(&repo).context("unknown repo")?)?;
            Some((repo, main, sha))
        } else {
            None
        };
        let _locks = space.lock_repos(repo.into_iter().chain([space.harness]))?;
        let reg = self.load()?;
        let current = reg.spaces.get(key).context("unknown space")?;
        ensure!(
            current.harness == space.harness,
            "space changed during creation"
        );
        let creation = current.creation(key, kind, repo, init)?;
        let mut rollback = super::file::Rollback::default();
        let result = (|| {
            let (id, mut w) = Self::build(&reg, &mut rollback, key, name, aliases, &creation)?;
            if let Some((repo, main, sha)) = prepared {
                let r = reg.repos.get(&repo).context("unknown repo")?;
                let dir = current.checkout_dir(repo, r);
                component(dir)?;
                let opened = add(&main, &w, &w.path, repo, dir, id.to_string(), sha)?;
                rollback.first_checkout(main, opened);
                w.link(repo, dir);
            }
            rollback.delivery = Some(self.state(id));
            self.deliver(id, &w, current)?;
            self.update(|latest, _| {
                ensure!(
                    latest
                        .spaces
                        .get(key)
                        .is_some_and(|s| s.harness == space.harness)
                        && repo.is_none_or(|id| latest
                            .repos
                            .get(&id)
                            .is_some_and(|r| r.archived_at.is_none())),
                    "space or repo changed during checkout"
                );
                latest.new_labels(key, name, aliases)?;
                if creation.automation {
                    self.automations().draft(id)?;
                }
                latest.workspaces.insert(id, w.clone());
                Ok((id, w))
            })
        })();
        if result.is_ok() {
            rollback.commit();
        }
        if let Err(e) = rollback.remove() {
            return result.context(format!("rollback failed: {e:#}"));
        }
        result
    }
}
