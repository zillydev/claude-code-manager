//! Local client guidance. Dotfiles supply the global layer and clients load workspace AGENTS.md natively.
mod codex;
mod doctor;
mod global;
pub(super) mod managed;
mod scripts;
mod trust;

use super::{git, guard, guard::Client, Opened, RegistryStore, Space, Workspace};
use anyhow::{ensure, Context, Result};
use managed::Outputs;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;

const INSTRUCTIONS: &str = include_str!("instructions.md");
const AUTOMATION: &str = include_str!("automation.md");
/// OpenCode reads instructions only from files.
const OPENCODE_AUTOMATION: &str = ".opencode/ccm-automation.md";

fn read_optional(path: &Path) -> Result<Option<String>> {
    if !path.try_exists()? && !path.is_symlink() {
        return Ok(None);
    }
    ensure!(
        path.canonicalize()? == path && path.is_file(),
        "expected a regular file at {}",
        path.display()
    );
    Ok(Some(fs::read_to_string(path)?))
}

fn rules(harness: &Path) -> Result<String> {
    let space = read_optional(&harness.join("rules.md"))?.unwrap_or_default();
    Ok(format!("{}\n\n{}\n", INSTRUCTIONS.trim_end(), space.trim()))
}

/// Where a session in a checkout finds the instruction files its client does not load from there.
fn parents(client: Client, space: &Space, w: &Workspace) -> String {
    let own = w.path.join("AGENTS.md");
    let told = |of_space: &str, of_workspace: &str| {
        if own.is_file() {
            format!("{of_space} and {of_workspace}.")
        } else {
            format!("{of_space}.")
        }
    };
    let shown = |file: &Path| file.to_string_lossy().escape_debug().to_string();
    let full = told(
        &format!(
            "Read the space instructions at `{}`",
            shown(&space.root.join("AGENTS.md"))
        ),
        &format!("the workspace instructions at `{}`", shown(&own)),
    );
    if matches!(client, Client::Claude) && full.chars().count() > 2800 {
        return told(
            "From the workspace root, read `../../AGENTS.md` for the space",
            "`AGENTS.md` for the workspace",
        );
    }
    full
}

fn checkout_name(checkout: &Path) -> String {
    let dir = checkout.file_name().unwrap_or_default().to_string_lossy();
    let mut name = String::new();
    for c in dir.chars() {
        if c.is_control() || c == '\\' {
            name.extend(c.escape_debug());
        } else if c == '`' {
            name.push_str("\\`");
        } else {
            name.push(c);
        }
    }
    name
}

fn in_place(checkout: &Path) -> bool {
    checkout.is_dir() && checkout.canonicalize().is_ok_and(|path| path == checkout)
}

fn repo_rule(checkout: &Path) -> Option<String> {
    if !in_place(checkout) {
        return None;
    }
    let file = ["AGENTS.md", "CLAUDE.md", ".claude/CLAUDE.md"]
        .into_iter()
        .find(|name| {
            checkout
                .join(name)
                .canonicalize()
                .is_ok_and(|path| path.starts_with(checkout) && path.is_file())
        })?;
    let dir = checkout_name(checkout);
    Some(format!(
        "Read `worktrees/{dir}/{file}` before changing this repo."
    ))
}

/// Where a checkout keeps its own skills, which stay there: clients load only the space's.
fn repo_skills(checkout: &Path) -> Option<String> {
    if !in_place(checkout) {
        return None;
    }
    let folder = [".agents/skills", ".claude/skills"]
        .into_iter()
        .find(|name| {
            checkout.join(name).canonicalize().is_ok_and(|path| {
                path.starts_with(checkout)
                    && fs::read_dir(path).is_ok_and(|mut entries| {
                        entries.any(|e| e.is_ok_and(|e| !managed::disposable(&e.file_name())))
                    })
            })
        })?;
    let dir = checkout_name(checkout);
    Some(format!("Its skills are in `worktrees/{dir}/{folder}/`."))
}

impl Opened {
    pub fn instruction_notice(&self) -> String {
        let rule = repo_rule(&self.path).unwrap_or_else(|| {
            let dir = checkout_name(&self.path);
            format!("Opened `worktrees/{dir}` without repo instructions.")
        });
        match repo_skills(&self.path) {
            Some(skills) => format!("{rule} {skills}"),
            None => rule,
        }
    }
}

fn worktrees_root(w: &Workspace) -> Result<Option<PathBuf>> {
    let base = w.path.join("worktrees");
    if !base.try_exists()? {
        return Ok(None);
    }
    ensure!(base.canonicalize()? == base, "redirected worktrees folder");
    Ok(Some(base))
}

/// What the open checkouts supply, a line each, and whether any has skills.
fn repo_pointers(w: &Workspace) -> Result<(Vec<String>, bool)> {
    let Some(base) = worktrees_root(w)? else {
        return Ok((Vec::new(), false));
    };
    let mut entries = fs::read_dir(base)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_cached_key(|entry| entry.file_name());
    let mut lines = Vec::new();
    let mut any_skills = false;
    for entry in entries {
        let checkout = entry.path();
        let skills = repo_skills(&checkout);
        any_skills |= skills.is_some();
        lines.extend(match (repo_rule(&checkout), skills) {
            (Some(rule), Some(skills)) => Some(format!("{rule} {skills}")),
            (None, Some(skills)) => {
                let dir = checkout_name(&checkout);
                Some(format!(
                    "`worktrees/{dir}` has no repo instructions. {skills}"
                ))
            }
            (rule, None) => rule,
        });
    }
    Ok((lines, any_skills))
}

fn out_of_date(e: &anyhow::Error) -> String {
    format!("done, but this workspace's guidance is out of date: {e:#}. Move your changes out of any file it preserved, delete that file and run ccm space sync")
}

fn skill_source(harness: &Path) -> Result<Option<PathBuf>> {
    let path = harness.join("skills");
    if !path.try_exists()? && !path.is_symlink() {
        return Ok(None);
    }
    ensure!(
        path.is_dir() && path.canonicalize()?.starts_with(harness),
        "unsafe skills directory {}",
        path.display()
    );
    Ok(Some(path))
}

fn copy_skills(src: &Path, dst: &Path, harness: &Path, depth: usize) -> Result<()> {
    ensure!(
        depth < 64 && src.canonicalize()?.starts_with(harness),
        "unsafe skill path {}",
        src.display()
    );
    if src.is_file() {
        fs::copy(src, dst)?;
        return Ok(());
    }
    ensure!(src.is_dir(), "invalid skill {}", src.display());
    fs::create_dir(dst)?;
    for entry in fs::read_dir(src)? {
        let e = entry?;
        let name = e.file_name();
        if name == ".git" || managed::disposable(&name) {
            continue;
        }
        copy_skills(&e.path(), &dst.join(name), harness, depth + 1)?;
    }
    Ok(())
}

impl RegistryStore {
    pub(super) fn state(&self, id: Uuid) -> PathBuf {
        self.dir.join("delivery").join(format!("{id}.json"))
    }

    fn root_rules(&self, name: &str, space: &Space, check: bool) -> Result<()> {
        let _guard = if check {
            None
        } else {
            Some(space.lock_repos([space.harness])?)
        };
        let harness = space.repo_path(space.harness);
        let guidance = rules(&harness)?;
        let skills = skill_source(&harness)?.is_some();
        if skills && !check {
            for w in self
                .load()?
                .workspaces
                .values()
                .filter(|w| w.space == name && w.archived_at.is_none())
            {
                let link = w.path.join(".claude/skills");
                ensure!(
                    !link.is_symlink(),
                    "resolve the workspace skills link at {} before publishing space skills",
                    link.display()
                );
            }
        }
        Outputs::apply(&space.root, &self.state(space.harness), check, |out| {
            out.generate("AGENTS.md", |dst| Ok(fs::write(dst, guidance)?));
            out.copy_text(Path::new(".ccm-space"), String::new());
            if skills {
                let target = format!("../repos/{}/skills", space.harness);
                out.link(".claude/skills", &target);
            }
        })
    }

    fn needs_delivery(&self, _id: Uuid, w: &Workspace, _space: &Space) -> Result<bool> {
        ensure!(
            w.in_place(),
            "missing or redirected folder {}",
            w.path.display()
        );
        Ok(true)
    }

    pub(super) fn deliver(
        &self,
        id: Uuid,
        w: &Workspace,
        space: &Space,
        automation: bool,
    ) -> Result<()> {
        self.workspace_rules(id, w, space, automation, false)
    }

    fn opencode_config(space: &Space, w: &Workspace, automation: bool) -> String {
        // OpenCode does not walk up to the space's own file outside the home folder.
        let mut told = vec![space.root.join("AGENTS.md")];
        if automation {
            told.push(w.path.join(OPENCODE_AUTOMATION));
        }
        let told: Vec<_> = told.iter().map(|file| file.to_string_lossy()).collect();
        serde_json::json!({ "instructions": told }).to_string()
    }

    fn workspace_rules(
        &self,
        id: Uuid,
        w: &Workspace,
        space: &Space,
        automation: bool,
        check: bool,
    ) -> Result<()> {
        if !self.needs_delivery(id, w, space)? {
            return Ok(());
        }
        let harness = space.repo_path(space.harness);
        let skills = skill_source(&harness)?;
        let staging = space.root.join("w");
        let config = Self::opencode_config(space, w, automation);
        Outputs::apply(&w.path, &self.state(id), check, |out| {
            if let Some(skills) = skills {
                out.generate_in(&staging, Path::new(".agents/skills"), |dst| {
                    copy_skills(&skills, dst, &harness, 0)
                });
            }
            out.copy_text_in(&staging, Path::new(".opencode/opencode.json"), config);
            if automation {
                out.copy_text_in(&staging, Path::new(OPENCODE_AUTOMATION), AUTOMATION.into());
            }
            let script = Path::new(".opencode/ccm-guard.sh");
            out.copy_text_in(&staging, script, Client::OpenCode.script(""));
            let asks = guard::opencode_plugin(&w.path.join(script));
            out.copy_text_in(&staging, Path::new(guard::OPENCODE_PLUGIN.0), asks);
            out.retire_workspace_hooks(&w.space);
        })
    }

    pub(super) fn refresh(&self, id: Uuid) -> Result<()> {
        let (_, space) = self.location(id)?;
        let _workspace = space.lock_workspace(id, None)?;
        let _guard = space.lock_repos([space.harness])?;
        let (w, space) = self.location(id)?;
        if w.archived_at.is_none() {
            let automation = self.automations().contains(id)?;
            self.deliver(id, &w, &space, automation)?;
        }
        Ok(())
    }

    /// `refresh` for a command that already did its work, so stale guidance is a warning.
    pub(super) fn refresh_warning(&self, id: Uuid) -> Option<String> {
        self.refresh(id).err().map(|e| out_of_date(&e))
    }

    /// Drops worktree entries with nothing to open or restore, keeping their repos as landed.
    fn drop_stale_links(&self, id: Uuid, w: &Workspace, space: &Space) -> Result<()> {
        if w.archived_at.is_none() {
            worktrees_root(w)?;
        }
        if w.stale_links()?.is_empty() {
            return Ok(());
        }
        // A command at work on the workspace, or one to resume, still owns its entries.
        let _workspace = space.lock_workspace(id, None)?;
        self.update_if(|reg, _| {
            let w = reg.workspaces.get_mut(&id).context("unknown workspace")?;
            let stale: Vec<_> = w.stale_links()?.into_iter().cloned().collect();
            w.repos.retain(|l| !stale.iter().any(|s| s.dir == l.dir));
            for link in &stale {
                w.record_landed(link.repo, reg.spaces[&w.space].kb);
            }
            Ok(((), !stale.is_empty()))
        })
    }

    pub fn sync(&self, key: Option<&str>) -> Result<usize> {
        let reg = self.load()?;
        if let Some(key) = key {
            ensure!(reg.spaces.contains_key(key), "unknown space {key}");
        }
        self.sync_hooks()?;
        let mut issues = Vec::new();
        let mut count = 0;
        for (name, space) in reg
            .spaces
            .iter()
            .filter(|(name, _)| key.is_none_or(|k| k == *name))
        {
            for (id, repo) in reg.repos.iter().filter(|(_, r)| r.space == *name) {
                let path = space.repo_path(*id);
                if path.join(".git").is_dir() {
                    let result = space
                        .lock_repos([*id])
                        .and_then(|_lock| git::verify_guard(&path, *id == space.harness, true));
                    if let Err(e) = result {
                        issues.push(format!("{}: {e:#}", repo.name));
                    }
                }
            }
            if let Err(e) = space.config() {
                issues.push(format!("{name}: {e:#}"));
                continue;
            }
            for (id, w) in reg.workspaces.iter().filter(|(_, w)| w.space == *name) {
                let active = w.archived_at.is_none();
                let result = self.drop_stale_links(*id, w, space).and_then(|()| {
                    // A clean workspace without skills needs neither a lock file nor a registry reload.
                    if active && self.needs_delivery(*id, w, space)? {
                        self.refresh(*id)?;
                    }
                    Ok(())
                });
                match result {
                    Ok(()) => count += usize::from(active),
                    Err(e) => issues.push(format!("{}: {e:#}", w.path.display())),
                }
            }
            if let Err(e) = self.root_rules(name, space, false) {
                issues.push(format!("{name}: {e:#}"));
            }
        }
        ensure!(
            issues.is_empty(),
            "synced {count} workspaces with errors:\n{}",
            issues.join("\n")
        );
        Ok(count)
    }

    pub(super) fn initialize(&self, name: &str, space: &Space) -> Result<()> {
        self.sync(Some(name)).with_context(||{
            format!("space {name} is registered but sync failed. Fix the errors and run ccm space sync {name}")
        })?;
        let harness = space.repo_path(space.harness);
        let setup = harness.join("setup");
        if setup.try_exists()? && setup.metadata()?.permissions().mode() & 0o111 != 0 {
            let run = || -> Result<()> {
                ensure!(
                    setup.canonicalize()? == setup && setup.is_file(),
                    "unsafe setup executable"
                );
                let output = git::timed(
                    Command::new(&setup)
                        .current_dir(&harness)
                        .env("CCM_SPACE", name)
                        .env("CCM_SPACE_ROOT", &space.root),
                    "harness setup",
                    git::LONG_LIMIT,
                )?;
                git::checked(output, "setup")?;
                Ok(())
            };
            run().with_context(|| {
                format!(
                    "space {name} is registered and synced but setup failed at {}",
                    setup.display()
                )
            })?;
        }
        Ok(())
    }

    pub fn session_context(&self, client: Client, cwd: &Path) -> Result<Option<String>> {
        let reg = self.load()?;
        let Ok(cwd) = cwd.canonicalize() else {
            return Ok(None);
        };
        let Some((id, w)) = reg
            .containing(&cwd)
            .filter(|(_, w)| w.archived_at.is_none())
        else {
            return Ok(None);
        };
        let space = &reg.spaces[&w.space];
        let _guard = space.lock_repos([space.harness])?;
        let (w, space) = self.location(id)?;
        if w.archived_at.is_some() || !cwd.starts_with(&w.path) || !w.in_place() {
            return Ok(None);
        }
        let mut layers = Vec::new();
        let needs_space = match client {
            Client::Claude | Client::OpenCode => false,
            Client::Agy => true,
            Client::Codex => {
                !space.root.join(".ccm-space").is_file()
                    || !self
                        .codex_home
                        .as_deref()
                        .is_some_and(codex::marker_configured)
                    || cwd
                        .ancestors()
                        .take_while(|dir| *dir != space.root)
                        .any(|dir| dir.join(".git").exists())
            }
        };
        if needs_space {
            layers.push(rules(&space.repo_path(space.harness))?);
        }
        // An unreadable store costs a session only the automation rules, never its space's or the checkout pointers.
        if self.automations().contains(id).unwrap_or(false) {
            layers.push(AUTOMATION.into());
        }
        if cwd
            .strip_prefix(w.path.join("worktrees"))
            .is_ok_and(|p| p.components().next().is_some())
        {
            layers.push(parents(client, &space, &w));
        }
        let (pointers, any_skills) = repo_pointers(&w)?;
        let mut text = layers.join("\n");
        if !pointers.is_empty() {
            let list = pointers.join("\n");
            if !text.is_empty() {
                text.push('\n');
            }
            if matches!(client, Client::Claude)
                && text.chars().count() + list.chars().count() > 9000
            {
                text.push_str("Read the instruction file in each `worktrees/<dir>` before changing that repo.");
                if any_skills {
                    text.push_str(
                        " Its skills are in `.agents/skills/` or `.claude/skills/` there.",
                    );
                }
            } else {
                text.push_str(&list);
            }
        }
        Ok(Some(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn automation_rules_leave_claude_room_for_the_checkout_pointers() {
        assert!(AUTOMATION.chars().count() <= 6000);
    }

    #[test]
    fn a_path_too_long_for_claude_is_said_relative_and_names_only_files_that_exist() {
        let tmp = tempfile::tempdir().unwrap();
        // Each control character is one byte on disk and five in the message.
        let part = "\u{1}".repeat(200);
        let root = tmp.path().join(&part).join(&part).join(&part);
        fs::create_dir_all(&root).unwrap();
        let store = RegistryStore::new(tmp.path());
        let space = crate::registry::testkit::space(&store, "dev", &root).unwrap();
        let (_, w) = store.create("dev", "one", &[]).unwrap();
        let of_space = "From the workspace root, read `../../AGENTS.md` for the space";
        assert_eq!(parents(Client::Claude, &space, &w), format!("{of_space}."));
        assert!(!parents(Client::Codex, &space, &w).contains("workspace instructions"));
        fs::write(w.path.join("AGENTS.md"), "## Context").unwrap();
        assert_eq!(
            parents(Client::Claude, &space, &w),
            format!("{of_space} and `AGENTS.md` for the workspace.")
        );
        assert!(parents(Client::Codex, &space, &w).contains("workspace instructions"));
    }

    #[test]
    fn pointers_reject_redirected_roots_and_nested_escape_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let base = root.join("worktrees");
        let checkout = base.join("app");
        let other = root.join("other");
        fs::create_dir_all(&checkout).unwrap();
        fs::create_dir(&other).unwrap();
        fs::write(other.join("CLAUDE.md"), "outside").unwrap();
        symlink(&other, checkout.join(".claude")).unwrap();
        symlink(&other, base.join("alias")).unwrap();
        assert!(repo_rule(&checkout).is_none());
        assert!(repo_rule(&base.join("alias")).is_none());
        fs::write(checkout.join("AGENTS.md"), "inside").unwrap();
        assert!(repo_rule(&checkout).is_some());
        fs::rename(&base, root.join("away")).unwrap();
        symlink("away", &base).unwrap();
        assert!(repo_rule(&checkout).is_none());
    }

    #[test]
    fn a_checkouts_skills_are_named_only_when_it_holds_some_itself() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let checkout = root.join("worktrees/app");
        let (agents, claude) = (checkout.join(".agents"), checkout.join(".claude"));
        let outside = root.join("outside");
        for dir in [&agents, &claude, &outside.join("skills/other")] {
            fs::create_dir_all(dir).unwrap();
        }
        let named = |folder: &str| Some(format!("Its skills are in `worktrees/app/{folder}/`."));
        assert_eq!(repo_skills(&checkout), None);
        fs::create_dir(agents.join("skills")).unwrap();
        fs::write(agents.join("skills/.DS_Store"), "").unwrap();
        assert_eq!(
            repo_skills(&checkout),
            None,
            "a folder with no skills in it"
        );
        fs::create_dir_all(claude.join("skills/run")).unwrap();
        assert_eq!(repo_skills(&checkout), named(".claude/skills"));
        fs::create_dir(agents.join("skills/run")).unwrap();
        assert_eq!(repo_skills(&checkout), named(".agents/skills"));
        fs::remove_dir_all(claude.join("skills")).unwrap();
        fs::remove_dir_all(&agents).unwrap();
        symlink(&outside, &agents).unwrap();
        assert_eq!(repo_skills(&checkout), None, "a parent that leads outside");
        fs::remove_file(&agents).unwrap();
        fs::create_dir(&agents).unwrap();
        symlink(outside.join("skills"), agents.join("skills")).unwrap();
        assert_eq!(repo_skills(&checkout), None, "a folder that leads outside");
        fs::create_dir_all(checkout.join("tools/skills/run")).unwrap();
        symlink("../tools/skills", claude.join("skills")).unwrap();
        assert_eq!(repo_skills(&checkout), named(".claude/skills"));
        symlink(&checkout, root.join("worktrees/alias")).unwrap();
        assert_eq!(repo_skills(&root.join("worktrees/alias")), None);
    }
}
