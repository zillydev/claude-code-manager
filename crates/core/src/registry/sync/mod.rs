//! Local client guidance. Dotfiles supply the global layer and clients load workspace AGENTS.md natively.
mod codex;
mod doctor;
mod managed;
mod rules;
mod trust;

use super::{git, guard::Client, RegistryStore, Space, Workspace};
use anyhow::{ensure, Context, Result};
use managed::Outputs;
use serde_json::json;
use std::{
    collections::BTreeMap,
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
    read_optional(&space.kind_dir(&w.kind).join("rules.md"))
}

fn repo_rules(w: &Workspace) -> Result<BTreeMap<String, PathBuf>> {
    let mut files = BTreeMap::new();
    let base = w.path.join("worktrees");
    if !base.try_exists()? {
        return Ok(files);
    }
    ensure!(base.canonicalize()? == base, "redirected worktrees folder");
    for entry in fs::read_dir(&base)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("invalid worktree name"))?;
        for filename in ["AGENTS.md", "CLAUDE.md"] {
            let file = entry.path().join(filename);
            if file.is_file() && file.canonicalize()?.starts_with(&w.path) {
                files.insert(name, file);
                break;
            }
        }
    }
    Ok(files)
}

pub(super) fn out_of_date(e: &anyhow::Error) -> String {
    format!("done, but this workspace's guidance is out of date: {e:#}. Move your changes out of any file it preserved, delete that file and run ccm space sync")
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
    pub fn with_codex_home(mut self, home: PathBuf) -> Self {
        self.codex_home = Some(home);
        self
    }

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
        if !check {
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
            })?;
        }
        let guidance = rules(&harness)?;
        Outputs::apply(&space.root, &self.state(space.harness), check, |out| {
            out.generate("AGENTS.md", |dst| Ok(fs::write(dst, guidance)?));
            if harness.join("skills").is_dir() {
                let target = format!("../repos/{}/skills", space.harness);
                out.link(".agents/skills", &target);
            }
        })
    }

    pub(super) fn deliver(&self, id: Uuid, w: &Workspace, space: &Space) -> Result<()> {
        self.workspace_rules(id, w, space, false)
    }
    fn workspace_rules(&self, id: Uuid, w: &Workspace, space: &Space, check: bool) -> Result<()> {
        let harness = space.repo_path(space.harness);
        let mut guidance = rules(&harness)?;
        let kind = kind_rules(space, w)?;
        if let Some(text) = &kind {
            guidance.push('\n');
            guidance.push_str(text);
        }
        let files = repo_rules(w)?;
        let plugin = format!(".agents/plugins/{}", w.space);
        Outputs::apply(&w.path, &self.state(id), check, |out| {
            if let Some(text) = kind {
                out.copy_text(
                    &Path::new(".claude/rules").join(format!("{}.md", w.kind)),
                    Ok(text),
                );
            }
            let agy = Path::new(".agents/ccm-guard.sh");
            out.copy_text(agy, Ok(Client::Agy.script("")));
            out.generate(&plugin, |dst| {
                fs::create_dir_all(dst.join("rules"))?;
                fs::write(
                    dst.join("plugin.json"),
                    serde_json::to_vec_pretty(&json!({"name":w.space}))?,
                )?;
                fs::write(dst.join("rules/AGENTS.md"), guidance)?;
                let hooks = json!({
                    "ccm-guards": {"PreToolUse": [{"matcher":"*", "hooks":[Client::Agy.hook(&w.path.join(agy))]}]}
                });
                fs::write(dst.join("hooks.json"), serde_json::to_vec_pretty(&hooks)?)?;
                if harness.join("skills").is_dir() {
                    copy_skills(&harness.join("skills"), &dst.join("skills"), &harness, 0)?;
                }
                Ok(())
            });
            let script = Path::new(".claude/ccm-guard.sh");
            out.copy_text(script, Ok(Client::Claude.script("")));
            out.generate(".claude/settings.json", |dst| {
                let settings = json!({
                    "autoMemoryEnabled": false,
                    "hooks": {"PreToolUse": [{"matcher":"*", "hooks":[Client::Claude.hook(&w.path.join(script))]}]}
                });
                fs::write(dst, serde_json::to_vec_pretty(&settings)?)?;
                Ok(())
            });
            if harness.join("skills").is_dir() {
                out.link(".agents/skills", format!("plugins/{}/skills", w.space));
                out.link(".claude/skills", format!("../{plugin}/skills"));
            }
            rules::copies(out, w, files);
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

    pub(super) fn sync_codex(&self) -> Result<()> {
        if let Some(home) = &self.codex_home {
            codex::install(home, self)?;
        }
        Ok(())
    }

    /// Drops worktree entries with nothing to open or restore, keeping their repos as landed.
    fn drop_stale_links(&self, id: Uuid, w: &Workspace, space: &Space) -> Result<()> {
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
        let mut issues = Vec::new();
        let mut count = 0;
        for (name, space) in reg
            .spaces
            .iter()
            .filter(|(name, _)| key.is_none_or(|k| k == *name))
        {
            if let Err(e) = self.root_rules(name, space, false) {
                issues.push(format!("{name}: {e:#}"));
            }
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
            for (id, w) in reg.workspaces.iter().filter(|(_, w)| w.space == *name) {
                let settled = self.drop_stale_links(*id, w, space);
                let active = w.archived_at.is_none();
                match settled.and_then(|()| if active { self.refresh(*id) } else { Ok(()) }) {
                    Ok(()) => count += usize::from(active),
                    Err(e) => issues.push(format!("{}: {e:#}", w.path.display())),
                }
            }
        }
        if let Err(e) = self.sync_codex() {
            issues.push(format!("{e:#}"));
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

    pub fn session_context(&self, cwd: &Path) -> Result<Option<String>> {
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
        if Outputs::interrupted(&self.state(id)) {
            self.refresh(id)?;
        } else {
            self.refresh_repo_rules(id, w)?;
        }
        let space = &reg.spaces[&w.space];
        let _guard = space.lock_repos([space.harness])?;
        let (w, space) = self.location(id)?;
        if w.archived_at.is_some() {
            return Ok(None);
        }
        let mut out = rules(&space.repo_path(space.harness))?;
        if let Some(text) = kind_rules(&space, &w)? {
            out.push('\n');
            out.push_str(&text);
        }
        for file in repo_rules(&w)?.into_values() {
            let rel = file.strip_prefix(&w.path)?;
            out.push_str(&format!(
                "\n<!-- {} -->\n{}\n",
                rel.display(),
                fs::read_to_string(&file)?.trim()
            ));
        }
        Ok(Some(out))
    }
}
