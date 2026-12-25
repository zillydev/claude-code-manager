//! Knowledge base reads pin a commit and batch its blobs under the repo lock.
mod frontmatter;
mod notes;
mod search;
mod snapshot;

use super::{
    git::{branch, git, predicate},
    open::fetch,
    RegistryStore,
};
use anyhow::{ensure, Context, Result};
use chrono::Local;
use notes::Problem;
pub use search::{Hit, Search};
use serde::Serialize;
use std::{collections::BTreeSet, fs, path::Path, time::Duration};

#[derive(Serialize)]
pub struct Read<T> {
    pub data: T,
    pub commit: String,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct Audit {
    pub notes: usize,
    pub errors: Vec<String>,
    pub stale: Vec<String>,
    pub oversized: Vec<String>,
    pub unlanded: Vec<String>,
}

fn revision(main: &Path, warnings: &mut Vec<String>) -> Result<String> {
    let recent = fs::metadata(main.join(".git/FETCH_HEAD"))
        .ok()
        .filter(|m| m.len() > 0)
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(600));
    if !recent {
        if let Err(e) = fetch(main) {
            warnings.push(format!("offline, using local kb: {e:#}"));
        }
    }
    let local = git(main, &["rev-parse", "HEAD"])?;
    if let Some(name) = branch(main)? {
        let remote = format!("refs/remotes/origin/{name}");
        if predicate(main, &["show-ref", "--verify", "--quiet", &remote])?
            && predicate(main, &["merge-base", "--is-ancestor", &local, &remote])?
        {
            return git(main, &["rev-parse", &remote]);
        }
    }
    Ok(local)
}

pub(super) fn check_changes(main: &Path, base: &str, rev: &str) -> Result<()> {
    let book = snapshot::read(main, rev, false)?;
    if book.errors.is_empty() {
        return Ok(());
    }
    let folders = book.schema.folders();
    let mut args = vec!["diff", "--no-renames", "--name-only", "-z", base, rev, "--"];
    args.extend(folders.iter().map(String::as_str));
    let paths = git(main, &args)?;
    let changed: BTreeSet<_> = paths.split_terminator('\0').collect();
    let touched = |error: &Problem| changed.contains(error.path.as_str());

    // A missing heading can become a missing file while the same link stays broken.
    let compare = book
        .errors
        .iter()
        .any(|e| !touched(e) && e.link_key().is_some());
    let previous = compare
        .then(|| snapshot::read(main, base, false))
        .transpose()?;
    let broken: BTreeSet<_> = previous
        .iter()
        .flat_map(|b| &b.errors)
        .filter_map(Problem::link_key)
        .collect();
    let blockers: Vec<_> = book
        .errors
        .iter()
        .filter(|e| touched(e) || e.link_key().is_some_and(|key| !broken.contains(&key)))
        .map(ToString::to_string)
        .collect();
    ensure!(
        blockers.is_empty(),
        "kb check failed. Fix these notes and retry:\n{}",
        blockers.join("\n")
    );
    Ok(())
}

pub(super) fn local_issues(main: &Path) -> Result<Vec<String>> {
    let head = git(main, &["--no-lazy-fetch", "rev-parse", "--verify", "HEAD"])?;
    Ok(snapshot::read(main, &head, true)?
        .errors
        .iter()
        .map(ToString::to_string)
        .collect())
}

fn unlanded(main: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut attached = BTreeSet::new();
    let list = git(main, &["worktree", "list", "--porcelain", "-z"])?;
    for record in list.split("\0\0") {
        let mut fields = record.split('\0');
        let Some(path) = fields.next().and_then(|s| s.strip_prefix("worktree ")) else {
            continue;
        };
        if let Some(name) = fields.find_map(|s| s.strip_prefix("branch refs/heads/")) {
            attached.insert(name);
            if Path::new(path) != main {
                out.push(format!("{path} ({name})"));
            }
        } else if Path::new(path)
            .parent()
            .is_some_and(|p| p.ends_with("worktrees"))
        {
            out.push(format!("{path} (detached)"));
        }
    }
    let branches = git(
        main,
        &[
            "for-each-ref",
            "--format=%(refname:strip=2)",
            "--no-merged=HEAD",
            "refs/heads",
        ],
    )?;
    for name in branches.lines().filter(|n| !attached.contains(n)) {
        out.push(format!(
            "branch {name} has unlanded commits without a checkout"
        ));
    }
    Ok(out)
}

impl RegistryStore {
    fn read_kb<T>(
        &self,
        key: &str,
        read: impl FnOnce(&Path, &str, &mut Vec<String>) -> Result<T>,
    ) -> Result<Read<T>> {
        let reg = self.load()?;
        let s = reg.spaces.get(key).context("unknown space")?;
        let id = s.kb.context("space has no kb configured")?;
        let _guard = s.lock_repos([id])?;
        let main = s.repo_path(id);
        ensure!(
            main.join(".git").is_dir(),
            "missing kb main copy {}",
            main.display()
        );
        let mut warnings = Vec::new();
        let commit = revision(&main, &mut warnings)?;
        let data = read(&main, &commit, &mut warnings)?;
        Ok(Read {
            data,
            commit,
            warnings,
        })
    }

    pub fn kb_search(
        &self,
        key: &str,
        query: &str,
        domain: Option<&str>,
        env: Option<&str>,
        limit: u32,
    ) -> Result<Read<Search>> {
        self.read_kb(key, |main, rev, _| {
            let book = snapshot::read(main, rev, false)?;
            book.search(query, domain, env, limit)
        })
    }

    pub fn kb_show(&self, key: &str, note: &str) -> Result<Read<String>> {
        self.read_kb(key, |main, rev, _| snapshot::show(main, rev, note))
    }

    pub fn kb_audit(&self, key: &str, days: u32) -> Result<Read<Audit>> {
        ensure!(days > 0, "--days must be positive");
        self.read_kb(key, |main, rev, _| {
            let book = snapshot::read(main, rev, false)?;
            let today = Local::now().date_naive();
            let mut audit = Audit {
                notes: book.notes.len(),
                errors: book.errors.iter().map(ToString::to_string).collect(),
                stale: vec![],
                oversized: vec![],
                unlanded: unlanded(main)?,
            };
            for n in book.notes {
                if let Some(date) = n
                    .verified
                    .filter(|&date| (today - date).num_days() > i64::from(days))
                {
                    audit.stale.push(format!("{} (verified {date})", n.path));
                }
                if n.lines > 150 {
                    audit
                        .oversized
                        .push(format!("{} ({} lines)", n.path, n.lines));
                }
            }
            Ok(audit)
        })
    }
}

pub(super) fn commit_notes(work: &Path, base: &str, message: &str) -> Result<()> {
    use super::git::{checked, run};
    use std::process::Command;
    ensure!(
        git(work, &["ls-files", "-u"])?.is_empty(),
        "resolve kb conflicts before landing"
    );
    let fork = git(work, &["merge-base", "HEAD", base])?;
    if git(work, &["status", "--porcelain", "--untracked-files=all"])?.is_empty() {
        return check_changes(work, &fork, "HEAD");
    }
    let staged_names = git(work, &["diff", "--cached", "--name-only", "-z"])?;
    let staged_names: BTreeSet<_> = staged_names.split_terminator('\0').collect();
    for name in git(work, &["diff", "--name-only", "-z"])?.split_terminator('\0') {
        ensure!(
            !staged_names.contains(name),
            "{name} has both staged and unstaged edits. Commit or reconcile them before landing"
        );
    }
    // Validate the exact prospective tree without changing the user's index on a failed check.
    let temp = tempfile::tempdir()?;
    let index = temp.path().join("index");
    let staged = |args: &[&str]| {
        let mut cmd = Command::new("git");
        cmd.current_dir(work)
            .env("GIT_INDEX_FILE", &index)
            .args(args);
        checked(
            run(&mut cmd, "preparing kb snapshot")?,
            "preparing kb snapshot",
        )
    };
    staged(&["read-tree", "HEAD"])?;
    staged(&["add", "--all"])?;
    let tree = staged(&["write-tree"])?;
    check_changes(work, &fork, &tree)?;
    git(work, &["add", "--all"])?;
    ensure!(
        git(work, &["write-tree"])? == tree,
        "kb changed while checking, review staged edits and retry"
    );
    git(work, &["commit", "-m", message])
        .context("kb commit failed, inspect the worktree and retry")?;
    Ok(())
}

#[cfg(test)]
mod tests;
