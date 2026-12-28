use super::{
    copies::{entries, holder, safe, Copy, Holder},
    git::{branch, git, predicate, quoted},
    open::{checkout, component, discard_unopened, fetch},
    removal::{finish_removals, removing},
    space::directory,
    ArchiveOptions, ArchiveResult, Link, RegistryStore, Space, Workspace,
};
use crate::{
    store::{json_file, paths::registry_json},
    todos::TodoStore,
};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::{collections::BTreeSet, fs, io, path::{Path, PathBuf}};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct CopyBlocker {
    pub repo: String,
    pub folder: PathBuf,
    pub reason: String,
}

pub struct Restored {
    pub workspace: Workspace,
    pub warnings: Vec<String>,
}

impl RegistryStore {
    /// `force` also pauses an enabled automation, as `ccm workspace archive --force` does.
    pub fn archive(&self, id: Uuid, force: bool) -> Result<ArchiveResult> {
        let options = ArchiveOptions {
            force,
            pause: force,
        };
        let outcome = self.archive_with(id, options)?;
        ensure!(
            !matches!(outcome, ArchiveResult::Enabled),
            "automation {id} is enabled. Use --force to pause and archive"
        );
        Ok(outcome)
    }

    pub fn archive_with(&self, id: Uuid, options: ArchiveOptions) -> Result<ArchiveResult> {
        let ArchiveOptions { force, pause } = options;
        let (_, s) = self.location(id)?;
        let _workspace = s.lock_workspace(id, None)?;
        let reg = self.load()?;
        let w = reg.workspaces.get(&id).context("unknown workspace")?;
        ensure!(w.path.canonicalize()? == w.path, "workspace folder changed");
        let mut copies = Vec::new();
        let mut blockers = Vec::new();
        for (name, read) in [("worktrees", false), ("read", true)] {
            let base = w.path.join(name);
            if !base.try_exists()? && !base.is_symlink() {
                continue;
            }
            ensure!(!base.is_symlink(), "refusing symlink {}", base.display());
            for path in entries(&base)? {
                match Copy::inspect(w, &reg, path.clone(), read) {
                    Ok(copy) => copies.push(copy),
                    Err(e) => blockers.push(CopyBlocker {
                        repo: path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                        folder: path,
                        reason: format!("{e:#}"),
                    }),
                }
            }
        }
        // A copy left by an interrupted archive no longer names this workspace.
        let left: Vec<_> = reg
            .repos
            .iter()
            .filter(|(id, r)| {
                w.archived_at.is_some()
                    && r.space == w.space
                    && removing(&s.repo_path(**id)).exists()
            })
            .map(|(id, _)| *id)
            .collect();
        let _locks = s.lock_repos(
            copies
                .iter()
                .map(|c| c.repo)
                .chain(w.repos.iter().map(|l| l.repo))
                .chain(left.iter().copied()),
        )?;
        let mut links = w.repos.clone();
        for c in &copies {
            let result = safe(&c.path).and_then(|_| branch(&c.path));
            match result {
                Ok(branch) if !c.read => {
                    links.retain(|l| l.dir != c.dir);
                    links.push(Link {
                        repo: c.repo,
                        dir: c.dir.clone(),
                        branch,
                    });
                }
                Ok(_) => (),
                Err(e) => blockers.push(CopyBlocker {
                    repo: reg.repos[&c.repo].name.clone(),
                    folder: c.path.clone(),
                    reason: format!("{e:#}"),
                }),
            }
        }
        if !blockers.is_empty() {
            return Ok(ArchiveResult::Unsafe(blockers));
        }
        let path = registry_json(&self.dir);
        let outcome = json_file::locked(&path, || {
            let mut reg = self.load()?;
            let w = reg.workspaces.get_mut(&id).context("unknown workspace")?;
            if w.archived_at.is_some() {
                return Ok(ArchiveResult::Archived(id, Box::new(w.clone())));
            }
            if !pause && self.automations().enabled(id)? {
                return Ok(ArchiveResult::Enabled);
            }
            if !force {
                if let Some(section) = reg.spaces[&w.space]
                    .kind(&w.kind)
                    .ok()
                    .and_then(|k| k.settings.archive_needs.as_ref())
                {
                    let path = w.path.join("AGENTS.md");
                    if !super::template::filled(&path, section)? {
                        return Ok(ArchiveResult::MissingSection {
                            path,
                            section: section.clone(),
                        });
                    }
                }
            }
            w.repos = links;
            w.archived_at = Some(chrono::Utc::now());
            let archived = w.clone();
            reg.validate()?;
            let commit = || {
                self.automations().archive(id, pause)?;
                json_file::save(&path, &reg)
            };
            if force {
                commit()?
            } else {
                let todos = TodoStore::new(&self.dir).without_open_todos(id, commit)?;
                if !todos.is_empty() {
                    return Ok(ArchiveResult::Blocked(todos));
                }
            }
            Ok(ArchiveResult::Archived(id, Box::new(archived)))
        })?;
        if matches!(outcome, ArchiveResult::Archived(..)) {
            let mut errors = vec![];
            let mut files = vec![];
            for c in copies {
                match c.remove(&s, id) {
                    Ok(left) => files.extend(left),
                    Err(e) => errors.push(format!("{}: {e:#}", c.path.display())),
                }
            }
            ensure!(
                errors.is_empty(),
                "workspace archived. Fix these copies and retry ccm workspace archive {id}:\n{}",
                errors.join("\n")
            );
            // A killed remover can leave only its recorded branch behind.
            if w.archived_at.is_some() {
                for repo in left {
                    let left = finish_removals(&s.repo_path(repo)).into_iter();
                    files.extend(left.filter(|l| l.origin.starts_with(&w.path)).map(|l| l.why));
                }
                for link in &w.repos {
                    if !w.path.join("worktrees").join(&link.dir).try_exists()? {
                        super::copies::delete_unused(
                            &s.repo_path(link.repo),
                            id,
                            &link.dir,
                            link.branch.as_deref(),
                        )?;
                    }
                }
            }
            let read = w.path.join("read");
            if read.try_exists()? {
                let finder = read.join(".DS_Store");
                if finder.try_exists()? {
                    fs::remove_file(finder)?;
                }
                fs::remove_dir(read)?;
            }
            ensure!(
                files.is_empty(),
                "workspace archived, but files are left:\n{}",
                files.join("\n")
            );
        }
        Ok(outcome)
    }

    pub fn unarchive(&self, id: Uuid) -> Result<Restored> {
        let (_, space) = self.location(id)?;
        let _workspace = space.lock_workspace(id, Some("restore"))?;
        let reg = self.load()?;
        let w = reg.workspaces.get(&id).context("unknown workspace")?;
        let plan = space.root.join("w").join(format!("{id}.restore.json"));
        let links = if w.archived_at.is_some() {
            w.repos.clone()
        } else if plan.try_exists()? {
            serde_json::from_slice(&fs::read(&plan)?)?
        } else {
            return Ok(Restored {
                workspace: w.clone(),
                warnings: vec![],
            });
        };
        let ids: BTreeSet<_> = links.iter().map(|l| l.repo).collect();
        let _locks = space.lock_repos(ids.iter().copied())?;
        if w.archived_at.is_some() {
            json_file::save(&plan, &links)?;
        }
        let workspace = self.update(|reg, _| {
            let w = reg.workspaces.get_mut(&id).context("unknown workspace")?;
            if w.archived_at.is_some() {
                self.automations()
                    .unarchive(id, chrono::Utc::now().timestamp_millis())?;
            }
            w.archived_at = None;
            for l in &mut w.repos {
                l.branch = None;
            }
            Ok(w.clone())
        })?;
        let mut warnings = vec![];
        let mut errors = vec![];
        for repo in ids {
            let r = reg
                .repos
                .get(&repo)
                .context("unknown repo in restore plan")?;
            ensure!(r.space == w.space, "invalid space in restore plan");
            if let Err(e) = fetch(&space.repo_path(repo)) {
                warnings.push(format!(
                    "{}: origin could not be checked, using local refs: {e:#}",
                    r.name
                ));
            }
        }
        for link in links {
            if let Some(name) = &link.branch {
                let repo = &reg.repos[&link.repo];
                match reopen(&space, w, &link, name) {
                    Ok(Reopened::Yes) => (),
                    Ok(Reopened::Gone(first)) => warnings.push(format!(
                        "branch {name} is gone. {first} ccm repo add {}{}",
                        repo.name,
                        if link.dir == repo.name {
                            String::new()
                        } else {
                            format!(" --as {}", link.dir)
                        }
                    )),
                    Ok(Reopened::Blocked(why)) => warnings.push(format!(
                        "branch {name} was not reopened: {why} run git -C {} worktree add {} {}",
                        quoted(space.repo_path(link.repo).display()),
                        quoted(w.path.join("worktrees").join(&link.dir).display()),
                        quoted(name)
                    )),
                    Err(e) => errors.push(format!("{} in {}: {e:#}", repo.name, link.dir)),
                }
            }
        }
        if !errors.is_empty() {
            errors.extend(warnings);
            anyhow::bail!(
                "retry ccm workspace unarchive {id} to restore:\n{}",
                errors.join("\n")
            );
        }
        fs::remove_file(plan)?;
        warnings.extend(migrate_legacy_claude_md(&w.path));
        drop(_locks);
        drop(_workspace);
        warnings.extend(self.refresh_warning(id));
        Ok(Restored {
            workspace,
            warnings,
        })
    }
}

/// Renames a legacy workspace `CLAUDE.md` to `AGENTS.md` when safe so Claude Code
/// does not skip parent space guidance, or returns a warning when manual cleanup is needed.
fn migrate_legacy_claude_md(workspace: &Path) -> Option<String> {
    let claude = workspace.join("CLAUDE.md");
    let meta = match claude.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            return Some(format!(
                "could not inspect {}: {e}; rename CLAUDE.md to AGENTS.md so Claude Code loads space guidance",
                claude.display()
            ));
        }
    };
    let agents = workspace.join("AGENTS.md");
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Some(format!(
            "{} is not a regular file; replace it with {} so Claude Code loads space guidance",
            claude.display(),
            agents.display()
        ));
    }
    match agents.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::rename(&claude, &agents) {
            Ok(()) => None,
            Err(e) => Some(format!(
                "could not rename {} to {}: {e}; rename it so Claude Code loads space guidance",
                claude.display(),
                agents.display()
            )),
        },
        Ok(_) => Some(format!(
            "workspace has both {} and {}; merge CLAUDE.md into AGENTS.md and remove CLAUDE.md so Claude Code loads space guidance",
            claude.display(),
            agents.display()
        )),
        Err(e) => Some(format!(
            "could not inspect {}: {e}; ensure only AGENTS.md exists so Claude Code loads space guidance",
            agents.display()
        )),
    }
}

enum Reopened {
    Yes,
    /// No branch to restore. Holds the words that lead to the command for a new one.
    Gone(String),
    /// Only the user can clear the way, so nothing waits for it.
    Blocked(String),
}

fn reopen(space: &Space, w: &Workspace, link: &Link, name: &str) -> Result<Reopened> {
    component(&link.dir)?;
    let main = space.repo_path(link.repo);
    let base = w.path.join("worktrees");
    directory(&base)?;
    let path = base.join(&link.dir);
    let mut occupied = false;
    if path.try_exists()? || path.is_symlink() {
        if super::catalog::main_of(&path).is_ok_and(|p| p == main)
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
