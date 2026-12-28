use super::{
    catalog::{main_of, owner},
    git::{branch, checked, clean, command_with_timeout, git, predicate, quoted},
    open::{component, default_branch, discard_stage, fetch, stage},
    removal::{finish_removals, remove_checkout},
    RegistryStore, Space, Workspace,
};
use crate::store::json_file;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path, time::Duration};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct Landed {
    pub sha: String,
    pub sync_space: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct Landing {
    repo: Uuid,
    dir: String,
    branch: String,
    tip: String,
    default: String,
    sha: String,
}

fn head(path: &Path) -> Result<String> {
    git(path, &["rev-parse", "HEAD"])
}

fn ancestor(path: &Path, base: &str, tip: &str) -> Result<bool> {
    predicate(path, &["merge-base", "--is-ancestor", base, tip])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Repo,
    Kb,
}

fn authorized(main: &Path, space: &Space, repo: Uuid, mode: Mode) -> Result<()> {
    if mode == Mode::Kb {
        ensure!(
            space.kb == Some(repo),
            "this checkout is not the space's kb"
        );
        git(main, &["remote", "get-url", "origin"]).context("kb has no origin")?;
        return Ok(());
    }
    ensure!(
        space.kb != Some(repo),
        "use ccm kb land for the knowledge base"
    );
    let account = space.config()?.github_account;
    for args in [
        &["remote", "get-url", "origin"][..],
        &["remote", "get-url", "--push", "--all", "origin"],
    ] {
        let url = git(main, args).context("missing origin: push to GitHub first")?;
        ensure!(
            url.lines().count() == 1 && owner(&url).is_ok_and(|s| s.eq_ignore_ascii_case(&account)),
            "origin is not owned by {account}. Please open a PR"
        );
    }
    Ok(())
}

fn scratch(main: &Path, base: &str, tip: &str, message: &str, mode: Mode) -> Result<String> {
    let from = if mode == Mode::Kb { tip } else { base };
    let path = stage(main, "", &["--detach"], from)?;
    let hooks = ["-c", "core.hooksPath=/dev/null"];
    let result = (|| {
        let operation = match mode {
            Mode::Repo => git(
                &path,
                &[hooks[0], hooks[1], "merge", "--squash", "--no-commit", tip],
            ),
            Mode::Kb => git(
                &path,
                &[hooks[0], hooks[1], "rebase", "--no-autostash", base],
            ),
        };
        if let Err(e) = operation {
            let conflicts = git(&path, &["diff", "--name-only", "--diff-filter=U"])?;
            return if conflicts.is_empty() {
                Err(e)
            } else {
                Err(e.context(format!("merge conflicts:\n{conflicts}")))
            };
        }
        match mode {
            Mode::Repo => {
                git(&path, &[hooks[0], hooks[1], "commit", "-m", message])?;
            }
            Mode::Kb => super::kb::check_changes(&path, base, "HEAD")
                .context("rebased kb is invalid, fix the original worktree and retry")?,
        }
        head(&path)
    })();
    // Only the private, hook-free integration checkout may be removed with unresolved conflicts.
    discard_stage(main, &path)
        .with_context(|| format!("remove temporary squash at {}", path.display()))?;
    result
}

const INSTALL_LIMIT: Duration = Duration::from_secs(600);

fn fast_forward(main: &Path, sha: &str, limit: Duration) -> Result<String> {
    let args = ["merge", "--ff-only", "--no-overwrite-ignore", sha];
    let out = match command_with_timeout(main, &args, limit) {
        Ok(out) => out,
        Err(e)
            if e.downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut) =>
        {
            let folder = quoted(main.display());
            let message = format!("{e}. The post-merge install did not finish. Run git -C {folder} hook run post-merge -- 0 after the fast-forward.");
            // Git moves HEAD before running post-merge. Retrying the merge cannot restart that hook.
            ensure!(head(main).is_ok_and(|h| h == sha), "{message}");
            return Ok(message);
        }
        Err(e) => return Err(e),
    };
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    checked(out, "git merge")?;
    Ok(stderr)
}

impl Landing {
    /// Why `work` holds more than what landed, and what to do about it.
    fn changed(&self, main: &Path, work: &Path) -> Result<Option<String>> {
        if main_of(work).ok().as_deref() != Some(main) {
            return Ok(Some("it is not this repo's checkout".into()));
        }
        let rebase = format!(
            "git -C {} rebase --onto origin/{} {}",
            quoted(work.display()),
            self.default,
            self.tip
        );
        if !git(work, &["status", "--porcelain"])?.is_empty() {
            return Ok(Some(format!(
                "it has uncommitted changes. To land them, commit them and run {rebase}"
            )));
        }
        if branch(work)?.as_ref() != Some(&self.branch) || head(work)? != self.tip {
            return Ok(Some(format!(
                "it has other commits. To land them, run {rebase}"
            )));
        }
        Ok(super::copies::safe(work)
            .err()
            .map(|why| {
                format!(
                    "{why:#}. Then run ccm repo rm {} and git -C {} branch -D {}",
                    quoted(&self.dir),
                    quoted(main.display()),
                    quoted(&self.branch)
                )
            }))
    }

    /// Answers whether the worktree is gone. Work added to it since the push stays there.
    fn finish(&self, main: &Path, w: &Workspace, warnings: &mut Vec<String>) -> Result<bool> {
        clean(main)?;
        ensure!(
            branch(main)?.as_ref() == Some(&self.default),
            "switch main copy to {} before retrying",
            self.default
        );
        let current = head(main)?;
        if !ancestor(main, &self.sha, &current)? {
            ensure!(
                ancestor(main, &current, &self.sha)?,
                "main copy diverged, inspect {} before retrying",
                main.display()
            );
            let stderr = fast_forward(main, &self.sha, INSTALL_LIMIT)?;
            if !stderr.is_empty() {
                warnings.push(stderr);
            }
        }
        let work = w.path.join("worktrees").join(&self.dir);
        if work.try_exists()? {
            if let Some(why) = self.changed(main, &work)? {
                warnings.push(format!("landed, but kept {}: {why}", work.display()));
                return Ok(false);
            }
            warnings.extend(remove_checkout(main, &work)?);
        } else {
            let left = finish_removals(main).into_iter();
            warnings.extend(left.filter(|l| l.origin == work).map(|l| l.why));
        }
        let reference = format!("refs/heads/{}", self.branch);
        if predicate(main, &["show-ref", "--verify", "--quiet", &reference])? {
            if let Some(other) = super::copies::holder(main, &reference)? {
                warnings.push(format!(
                    "landed, but kept branch {}, which is in use at {}",
                    self.branch,
                    other.path.display()
                ));
            } else if git(main, &["rev-parse", "--verify", &reference])? != self.tip {
                warnings.push(format!(
                    "landed, but kept branch {}, which has other commits. To land them, open it in a worktree and run git rebase --onto origin/{} {}",
                    self.branch, self.default, self.tip
                ));
            } else {
                super::copies::delete_branch(main, &reference, &self.tip)?;
            }
        }
        Ok(true)
    }
}

impl RegistryStore {
    pub fn land(&self, id: Uuid, dir: &str, message: &str) -> Result<Landed> {
        self.land_worktree(id, dir, message, Mode::Repo)
    }

    pub fn kb_land(&self, id: Uuid, dir: &str, message: &str) -> Result<Landed> {
        self.land_worktree(id, dir, message, Mode::Kb)
    }

    fn land_worktree(&self, id: Uuid, dir: &str, message: &str, mode: Mode) -> Result<Landed> {
        component(dir)?;
        ensure!(!message.trim().is_empty(), "empty commit message");
        let (_, space) = self.location(id)?;
        let _workspace = space.lock_workspace(id, Some("land"))?;
        let (w, _) = self.location(id)?;
        w.active()?;
        let journal = space.root.join("w").join(format!("{id}.land.json"));
        let pending: Option<Landing> = if journal.try_exists()? {
            Some(serde_json::from_slice(&fs::read(&journal)?)?)
        } else {
            None
        };
        let repo = match &pending {
            Some(p) => {
                let command = if space.kb == Some(p.repo) {
                    "kb"
                } else {
                    "repo"
                };
                ensure!(p.dir == dir, "finish ccm {command} land {} first", p.dir);
                p.repo
            }
            None => self.worktree(id, dir)?.2.repo,
        };
        let _lock = space.lock_repos([repo])?;
        let main = space.repo_path(repo);
        authorized(&main, &space, repo, mode)?;
        let command = if mode == Mode::Kb {
            "ccm kb land"
        } else {
            "ccm repo land"
        };
        let landing = if let Some(p) = pending {
            fetch(&main)?;
            let base = format!("refs/remotes/origin/{}", p.default);
            if !ancestor(&main, &p.sha, &base)? {
                fs::remove_file(&journal)?;
                anyhow::bail!("origin lacks the pending commit {}. The worktree is intact, retry {command} {dir}",p.sha);
            }
            p
        } else {
            let work = w.path.join("worktrees").join(dir);
            ensure!(main_of(&work)? == main, "worktree changed");
            if mode == Mode::Repo {
                super::copies::safe(&work)?;
            }
            clean(&main)?;
            let name =
                branch(&work)?.context("cannot land detached HEAD, create a branch first")?;

            fetch(&main)?;
            let default = default_branch(&main)?;
            ensure!(
                name != default && branch(&main)?.as_ref() == Some(&default),
                "main copy must be on {default}, worktree on its own branch"
            );
            let base = format!("refs/remotes/origin/{default}");
            ensure!(
                ancestor(&main, "HEAD", &base)?,
                "main copy has commits origin lacks"
            );
            let rebase = || format!("git -C {} rebase origin/{default}", work.display());
            if mode == Mode::Kb {
                super::kb::commit_notes(&work, &base, message)?;
                ensure!(
                    git(
                        &work,
                        &[
                            "rev-list",
                            "--merges",
                            "--max-count=1",
                            &format!("{base}..HEAD")
                        ]
                    )?
                    .is_empty(),
                    "landing would drop a merge commit. Run {} and retry {command}",
                    rebase()
                );
                super::copies::safe(&work)?;
            }
            let tip = head(&work)?;
            let sha = scratch(&main, &base, &tip, message, mode).with_context(|| {
                if mode == Mode::Kb {
                    return format!(
                        "Run {}, resolve any conflicts and retry {command}",
                        rebase()
                    );
                }
                format!(
                    "worktree kept at {}. Resolve any errors there and retry {command} {dir}",
                    work.display()
                )
            })?;
            let p = Landing {
                repo,
                dir: dir.into(),
                tip,
                branch: name,
                default,
                sha,
            };
            // Once the push starts, only the remote can tell a retry whether it took effect.
            json_file::save(&journal, &p)?;
            let dest = format!("{}:refs/heads/{}", p.sha, p.default);
            if let Err(error) = git(
                &main,
                &["-c", "core.hooksPath=/dev/null", "push", "origin", &dest],
            ) {
                if fetch(&main).is_ok() && !ancestor(&main, &p.sha, &base)? {
                    fs::remove_file(&journal)?;
                }
                return Err(error.context(format!(
                    "push failed. Check origin and retry {command} {dir}"
                )));
            }
            p
        };
        let mut warnings = Vec::new();
        let removed = landing.finish(&main, &w, &mut warnings).with_context(|| {
            format!(
                "origin accepted {}. Retry {command} {dir} -m <message> to finish",
                landing.sha
            )
        })?;
        self.update(|reg, _| {
            let w = reg.workspaces.get_mut(&id).context("unknown workspace")?;
            match mode {
                Mode::Repo => {
                    w.record_landed(repo, space.kb);
                    if removed {
                        w.repos.retain(|l| l.dir != dir);
                    } else {
                        w.link(repo, dir);
                    }
                }
                Mode::Kb if !removed => (),
                Mode::Kb => w.repos.retain(|l| l.repo != repo || l.dir != dir),
            }
            Ok(())
        })?;
        fs::remove_file(journal)?;
        drop(_lock);
        drop(_workspace);
        let delivery = if space.harness == repo {
            self.sync(Some(&w.space)).map(|_| ())
        } else {
            self.refresh(id)
        };
        if let Err(e) = delivery {
            warnings.push(format!(
                "landed {}, delivery failed: {e:#}. Run ccm space sync {}",
                landing.sha, w.space
            ));
        }
        Ok(Landed {
            warnings,
            sha: landing.sha,
            sync_space: (space.harness == repo).then_some(w.space),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_timed_out_post_merge_install_can_be_run_again_after_head_moves() {
        assert_eq!(INSTALL_LIMIT.as_secs(), 600);
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("test's main");
        fs::create_dir(&main).unwrap();
        let run = |args: &[&str]| git(&main, args).unwrap();
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.name", "test"]);
        run(&["config", "user.email", "test@example.org"]);
        run(&["config", "core.hooksPath", ".git/hooks"]);
        for name in ["base", "next"] {
            run(&["commit", "-q", "--allow-empty", "-m", name]);
        }
        let sha = head(&main).unwrap();
        run(&["reset", "--hard", "HEAD~"]);
        let hook = main.join(".git/hooks/post-merge");
        fs::write(&hook, "#!/bin/sh\nif [ ! -f started ]; then touch started; sleep 30; fi\necho \"$1\" > installed\n").unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        let warning = fast_forward(&main, &sha, Duration::from_secs(1)).unwrap();
        assert!(warning.contains("install did not finish"), "{warning}");
        assert_eq!(head(&main).unwrap(), sha);
        assert!(main.join("started").exists() && !main.join("installed").exists());
        let command = warning
            .split_once("Run ")
            .unwrap()
            .1
            .split_once(" after the fast-forward")
            .unwrap()
            .0;
        let out = super::super::git::run(
            std::process::Command::new("/bin/sh").args(["-c", command]),
            "retry install",
        )
        .unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(fs::read_to_string(main.join("installed")).unwrap(), "0\n");
    }
}
