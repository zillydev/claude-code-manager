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

fn kind_rules(space: &Space, w: &Workspace) -> Result<Option<String>> {
    if space.kind(&w.kind).is_err() {
        return Ok(None);
    }
    let file = space.kind_dir(&w.kind).join("rules.md");
    let text = read_optional(&file)?;
    if let Some(text) = &text {
        super::kinds::check_rules(&file, text)?;
    }
    Ok(text)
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

fn repo_rule(checkout: &Path) -> Option<String> {
    if !checkout.is_dir() || checkout.canonicalize().ok()? != checkout {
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

impl Opened {
    pub fn instruction_notice(&self) -> String {
        repo_rule(&self.path).unwrap_or_else(|| {
            let dir = checkout_name(&self.path);
            format!("Opened `worktrees/{dir}` without repo instructions.")
        })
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

fn repo_rules(w: &Workspace) -> Result<Vec<String>> {
    let Some(base) = worktrees_root(w)? else {
        return Ok(Vec::new());
    };
    let mut entries = fs::read_dir(base)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_cached_key(|entry| entry.file_name());
    Ok(entries
        .into_iter()
        .filter_map(|entry| repo_rule(&entry.path()))
        .collect())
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

    fn sync_kinds(&self, name: &str, space: &Space) -> Result<()> {
        let _guard = space.lock_repos([space.harness])?;
        let harness = space.repo_path(space.harness);
        let config = space.config()?;
        super::kinds::layout(&harness, &config.kinds)?;
        self.update_if(|reg, _| {
            let current = reg
                .spaces
                .get_mut(name)
                .context("space removed during sync")?;
            ensure!(
                current.harness == space.harness,
                "space changed during sync"
            );
            let changed = current.kinds != config.kinds;
            current.kinds = config.kinds;
            Ok(((), changed))
        })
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

    pub(super) fn deliver(&self, id: Uuid, w: &Workspace, space: &Space) -> Result<()> {
        self.workspace_rules(id, w, space, false)
    }

    fn opencode_config(space: &Space, w: &Workspace) -> Result<String> {
        // OpenCode does not walk up to the space's own file outside the home folder.
        let mut told = vec![space.root.join("AGENTS.md")];
        if kind_rules(space, w)?.is_some() {
            told.push(space.kind_dir(&w.kind).join("rules.md"));
        }
        let told: Vec<_> = told.iter().map(|file| file.to_string_lossy()).collect();
        Ok(serde_json::json!({ "instructions": told }).to_string())
    }

    pub(super) fn refresh_opencode_config(
        &self,
        id: Uuid,
        w: &Workspace,
        space: &Space,
    ) -> Result<()> {
        let staging = space.root.join("w");
        let config = Self::opencode_config(space, w)?;
        Outputs::update(&w.path, &self.state(id), |out| {
            out.copy_text_in(&staging, Path::new(".opencode/opencode.json"), config);
        })
    }

    fn workspace_rules(&self, id: Uuid, w: &Workspace, space: &Space, check: bool) -> Result<()> {
        if !self.needs_delivery(id, w, space)? {
            return Ok(());
        }
        let harness = space.repo_path(space.harness);
        let skills = skill_source(&harness)?;
        let staging = space.root.join("w");
        let config = Self::opencode_config(space, w)?;
        Outputs::apply(&w.path, &self.state(id), check, |out| {
            if let Some(skills) = skills {
                out.generate_in(&staging, Path::new(".agents/skills"), |dst| {
                    copy_skills(&skills, dst, &harness, 0)
                });
            }
            out.copy_text_in(&staging, Path::new(".opencode/opencode.json"), config);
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
            self.deliver(id, &w, &space)?;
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
            if let Err(e) = self.sync_kinds(name, space) {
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
        if let Some(text) = kind_rules(&space, &w)? {
            layers.push(text);
        }
        if cwd
            .strip_prefix(w.path.join("worktrees"))
            .is_ok_and(|p| p.components().next().is_some())
        {
            let space_file = space.root.join("AGENTS.md");
            let workspace_file = w.path.join("AGENTS.md");
            let parents = format!(
                "Read the space instructions at `{}` and the workspace instructions at `{}`.",
                space_file.to_string_lossy().escape_debug(),
                workspace_file.to_string_lossy().escape_debug()
            );
            layers.push(if matches!(client, Client::Claude) && parents.chars().count() > 2800 {
                "From the workspace root, read `../../AGENTS.md` for the space and `AGENTS.md` for the workspace.".into()
            } else {
                parents
            });
        }
        let pointers = repo_rules(&w)?;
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
}
