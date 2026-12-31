use super::super::{catalog::main_of, copies, kb};
use super::{
    codex, git,
    managed::strays,
    scripts::{Extractor, EXTRACTOR},
    trust, RegistryStore, Space,
};
use anyhow::{ensure, Context, Result};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};
use uuid::Uuid;

fn check_extractor(extractor: Extractor) -> Result<()> {
    let repair = match extractor {
        Extractor::Plutil => "Restore /usr/bin/plutil for Claude and Antigravity hooks, then rerun ccm space doctor",
        Extractor::Python => "Install Python 3 and put python3 on PATH for Claude and Antigravity hooks, then rerun ccm space doctor",
    };
    let probe = format!(
        r#"printf '%s' '{{"cwd":"/"}}' | {}"#,
        extractor.command("cwd")
    );
    let out = git::timed(
        Command::new("/bin/sh").args(["-c", &probe]),
        "hook JSON extractor",
        std::time::Duration::from_secs(3),
    )
    .context(repair)?;
    ensure!(
        out.status.success() && out.stdout.trim_ascii() == b"/",
        "{repair}"
    );
    Ok(())
}

fn external(name: &str, space: &Space) -> Result<String> {
    let root = space.repo_path(space.harness);
    let file = root.join("doctor");
    if !file.try_exists()? {
        return Ok(String::new());
    }
    ensure!(
        file.canonicalize()? == file
            && file.is_file()
            && file.metadata()?.permissions().mode() & 0o111 != 0,
        "make {} executable with chmod +x",
        file.display()
    );
    let out = git::run(
        Command::new(&file)
            .current_dir(&root)
            .env("CCM_SPACE", name)
            .env("CCM_SPACE_ROOT", &space.root),
        "harness doctor",
    )?;
    git::checked(out, "harness doctor")
}

fn report_strays(root: &Path, issues: &mut Vec<String>) {
    issues.extend(strays(root).iter().map(|path| {
        format!("leftover sync folder {}. A ccm command that was killed can leave one. If no ccm command is running, save anything you need from it and delete it", path.display())
    }));
}

impl RegistryStore {
    pub fn doctor(&self, key: Option<&str>) -> Result<Vec<String>> {
        let reg = self.load().context(
            "repair registry.json from a backup in a terminal, then run ccm space doctor",
        )?;
        ensure!(
            !reg.spaces.is_empty(),
            "no spaces registered. Use ccm space add"
        );
        if let Some(key) = key {
            ensure!(
                reg.spaces.contains_key(key),
                "unknown space {key}. Run ccm space ls"
            );
        }
        let mut issues = Vec::new();
        let mut notes = Vec::new();
        let mut warnings = Vec::new();
        if let Err(e) = check_extractor(EXTRACTOR) {
            issues.push(format!("Hook JSON extraction failed. {e:#}"));
        }
        for installation in self.installations() {
            if let Some(home) = installation.path.parent() {
                report_strays(home, &mut issues);
            }
            if let Err(e) = installation.check() {
                issues.push(format!("{} {}: {e:#}. Repair any malformed JSON or edited scripts and run ccm space sync", installation.client.name(), installation.path.display()));
            }
        }
        if let Some(home) = &self.codex_home {
            if !codex::marker_configured(home) {
                issues.push(format!(
                    "Set project_root_markers = [\".git\", \".ccm-space\"] in {} for Codex",
                    home.join("config.toml").display()
                ));
            }
            let status = trust::status(home);
            if !matches!(status, Ok(trust::Status::Absent)) {
                match status {
                    Ok(trust::Status::Pending(problem)) => issues.push(problem),
                    Err(e) => warnings.push(format!(
                        "Warning: cannot read Codex hook status: {e:#}. {}",
                        trust::APPROVE
                    )),
                    _ => (),
                }
            }
        }
        let automations = match self.automations().load() {
            Ok(data) => data.automations,
            Err(e) => {
                issues.push(format!("{e:#}. Inspect with ccm automation doctor"));
                Default::default()
            }
        };
        for (name, space) in reg
            .spaces
            .iter()
            .filter(|(n, _)| key.is_none_or(|s| s == *n))
        {
            let repair = format!("save any local edits and run ccm space sync {name}");
            let harness = space.repo_path(space.harness);
            match space.config() {
                Err(e) => issues.push(format!(
                    "{name}: {e:#}. Correct committed space.toml with ccm repo add {}",
                    reg.repos[&space.harness].name
                )),
                Ok(cfg) => {
                    match super::super::legacy::committed(&harness, Some(&cfg)) {
                        Ok(left) if !left.is_empty() => warnings.push(format!(
                            "Warning: {name} harness still has {}, which ccm ignores. Remove with ccm repo add {}",
                            left.join(", "),
                            reg.repos[&space.harness].name
                        )),
                        Ok(_) => (),
                        Err(e) => issues.push(format!("{name}: {e:#}")),
                    }
                    if cfg.kb.as_deref() != space.kb.map(|id| reg.repos[&id].url.as_str()) {
                        issues.push(format!("{name}: kb registration differs from space.toml. Review ccm space ls and ccm space add"));
                    }
                }
            }
            if !harness.join("rules.md").is_file() {
                issues.push(format!(
                    "missing {}. Restore it via ccm repo add {}",
                    harness.join("rules.md").display(),
                    reg.repos[&space.harness].name
                ));
            }
            if let Err(e) = self.root_rules(name, space, true) {
                issues.push(format!("{name}: {e:#}. {repair}"));
            }
            for (id, r) in reg.repos.iter().filter(|(_, r)| r.space == *name) {
                let root = space.repo_path(*id);
                if !root.join(".git").is_dir() || root.canonicalize().ok().as_ref() != Some(&root) {
                    issues.push(format!(
                        "missing or redirected main copy {}. Restore with ccm repo add {}",
                        root.display(),
                        r.name
                    ));
                    continue;
                }
                if let Err(e) = git::verify_guard(&root, space.harness == *id, false) {
                    issues.push(format!("{}: {e:#}. {repair}", r.name));
                }
                if git::git(&root, &["remote", "get-url", "origin"])
                    .as_deref()
                    .ok()
                    != Some(r.url.as_str())
                {
                    issues.push(format!("{}: origin differs from registry. Inspect git -C {} remote -v and correct with git remote set-url origin",r.name,root.display()));
                }
                match git::git(&root, &["worktree", "list", "--porcelain", "-z"]) {
                    Ok(list) => {
                        for path in list.split('\0').filter_map(|s| s.strip_prefix("worktree ")) {
                            if !Path::new(path).is_dir() {
                                issues.push(format!("missing checkout {path}. Restore it or inspect git -C {} worktree prune --dry-run",root.display()));
                            }
                        }
                    }
                    Err(e) => issues.push(format!(
                        "{}: {e:#}. Inspect git -C {} worktree list",
                        r.name,
                        root.display()
                    )),
                }
                let left = super::super::removal::removing(&root);
                if left.exists() {
                    issues.push(format!("unfinished checkout removal in {}. The next command that opens or removes a worktree of {} retries it. If that fails, save any files you need from it and delete it",left.display(),r.name));
                }
                if space.kb == Some(*id) {
                    match kb::local_issues(&root) {
                        Ok(errors) if !errors.is_empty() => {
                            let report = errors.join("\n");
                            warnings.push(format!(
                                "{name} kb check warnings. Fix with ccm repo add kb and ccm kb land:\n{report}"
                            ));
                        }
                        Ok(_) => (),
                        Err(e) => {
                            let path = root.display();
                            issues.push(format!(
                                "kb: {e:#}. Inspect git -C {path} show HEAD:kb.toml"
                            ));
                        }
                    }
                }
            }
            let work = space.root.join("w");
            report_strays(&space.root, &mut issues);
            report_strays(&work, &mut issues);
            if let Ok(entries) = fs::read_dir(&work) {
                for entry in entries.flatten() {
                    if let Ok(id) = Uuid::parse_str(&entry.file_name().to_string_lossy()) {
                        if reg
                            .workspaces
                            .get(&id)
                            .is_none_or(|w| w.path != entry.path())
                        {
                            issues.push(format!("unregistered workspace {}. An interrupted ccm workspace create can leave one. If none is running, save anything you need from it, remove any checkout in it with git worktree remove and delete it",entry.path().display()));
                        }
                    }
                }
            }
            for (id, w) in reg.workspaces.iter().filter(|(_, w)| w.space == *name) {
                if !w.in_place() {
                    issues.push(format!(
                        "missing workspace {}. Restore this folder from backup, then {repair}",
                        w.path.display()
                    ));
                    continue;
                }
                report_strays(&w.path, &mut issues);
                let mut unfinished = false;
                for (suffix, command) in [
                    ("land", "ccm repo land or ccm kb land"),
                    ("rm", "ccm repo rm"),
                    ("restore", "ccm workspace unarchive"),
                ] {
                    if work.join(format!("{id}.{suffix}.json")).exists() {
                        unfinished = true;
                        issues.push(format!("unfinished {suffix} for {id}. Retry {command}"));
                    }
                }
                let stale = w.stale_links()?;
                // The unfinished command settles its own entries, and sync waits for it.
                if !unfinished && !stale.is_empty() {
                    let dirs: Vec<_> = stale.iter().map(|l| l.dir.as_str()).collect();
                    let why = if w.archived_at.is_some() {
                        "with no branch to restore"
                    } else {
                        "that are gone from disk"
                    };
                    issues.push(format!(
                        "workspace {id} lists worktrees {why}: {}. Run ccm space sync {name}",
                        dirs.join(", ")
                    ));
                }
                for group in ["worktrees", "read"] {
                    let folder = w.path.join(group);
                    if folder.is_symlink() {
                        issues.push(format!(
                            "redirected {}. Inspect with git worktree list",
                            folder.display()
                        ));
                        continue;
                    }
                    if !folder.try_exists()? {
                        continue;
                    }
                    for path in copies::entries(&folder)? {
                        let main = main_of(&path).ok();
                        let repo = reg.repos.iter().find(|(id, r)| {
                            r.space == *name && Some(space.repo_path(**id)) == main
                        });
                        if w.archived_at.is_some() {
                            issues.push(format!(
                                "remaining {}. Retry ccm workspace archive {id}",
                                path.display()
                            ));
                        } else if let Some((repo, _)) = repo {
                            if group == "worktrees"
                                && !w
                                    .repos
                                    .iter()
                                    .any(|l| l.repo == *repo && path.ends_with(&l.dir))
                            {
                                issues.push(format!("unlinked {}. Inspect git worktree list before ccm workspace archive {id}",path.display()));
                            }
                        } else if let Some(main) = main {
                            let op = if group == "read" { "read" } else { "add" };
                            let save = if group == "read" && copies::safe(&path).is_ok() {
                                "If the snapshot holds no local work, delete it with git worktree remove."
                            } else {
                                "Preserve the checkout with git worktree move to a free path under scratch/."
                            };
                            issues.push(format!(
                                "missing repo registration for {}. Run ccm repo ls and verify the current name against origin in {}. {save} Then run ccm repo {op} <current-name> from {}.",
                                path.display(), main.display(), w.path.display()
                            ));
                        } else {
                            issues.push(format!("invalid checkout {}. Inspect git worktree list and run git worktree repair",path.display()));
                        }
                    }
                }
                if w.archived_at.is_none() {
                    if let Err(e) = self.workspace_rules(*id, w, space, automations.contains_key(id), true) {
                        issues.push(format!("{}: {e:#}. {repair}", w.path.display()));
                    }
                }
            }
            match external(name, space) {
                Ok(msg) => notes.push(format!(
                    "{name}: {}",
                    if msg.is_empty() { "ok" } else { &msg }
                )),
                Err(e) => issues.push(format!(
                    "{name}: {e:#}. Fix the harness check and rerun ccm space doctor {name}"
                )),
            }
        }
        if !issues.is_empty() {
            issues.extend(warnings);
            anyhow::bail!("{}", issues.join("\n"));
        }
        notes.extend(warnings);
        Ok(notes)
    }
}
