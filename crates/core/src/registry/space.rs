use super::{file::Rollback, RegistryStore, Repo, Space};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(crate) fn validate_space_name(name: &str) -> Result<()> {
    ensure!(
        (1..=64).contains(&name.len())
            && name.bytes().enumerate().all(|(i, b)| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || (i > 0 && matches!(b, b'_' | b'-'))
            }),
        "invalid space name {name:?}, expected [a-z0-9][a-z0-9_-]{{0,63}}"
    );
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpaceConfig {
    #[serde(deserialize_with = "super::kinds::ordered")]
    pub kinds: Vec<super::WorkspaceKind>,
    pub clone: String,
    pub github_account: String,
    pub kb: Option<String>,
    #[serde(default)]
    pub protected_files: Vec<String>,
}

impl SpaceConfig {
    pub fn parse(text: &str) -> Result<Self> {
        let config: Self = toml::from_str(text).context("invalid space.toml")?;
        ensure!(
            !config.clone.trim().is_empty() && !config.github_account.trim().is_empty(),
            "space.toml requires clone and github_account"
        );
        ensure!(
            config.kb.as_ref().is_none_or(|url| !url.trim().is_empty()),
            "empty kb in space.toml"
        );
        super::kinds::validate(&config.kinds)?;
        Ok(config)
    }
}

fn checkout(
    space: &str,
    root: &Path,
    id: Uuid,
    url: &str,
    harness: bool,
    rollback: &mut Rollback,
) -> Result<(Repo, PathBuf)> {
    let tail = url
        .trim_end_matches('/')
        .rsplit(['/', ':'])
        .next()
        .unwrap_or_default();
    let name = tail.strip_suffix(".git").unwrap_or(tail);
    ensure!(!name.is_empty(), "missing repo name in git URL");
    let dir = root.join("repos").join(id.to_string());
    rollback.create(&dir)?;
    super::git::clone(url, &dir, &dir, harness)?;
    let repo = Repo {
        space: space.into(),
        name: name.into(),
        aliases: vec![],
        github_id: None,
        url: url.into(),
        created_at: chrono::Utc::now(),
        archived_at: None,
    };
    Ok((repo, dir))
}

pub(super) fn directory(path: &Path) -> Result<()> {
    fs::create_dir_all(path).with_context(|| format!("creating {}", path.display()))?;
    ensure!(
        path.canonicalize()? == path,
        "expected canonical directory {}",
        path.display()
    );
    Ok(())
}

impl super::Registry {
    fn check_root(&self, root: &Path) -> Result<()> {
        for (key, space) in &self.spaces {
            ensure!(
                !root.starts_with(&space.root) && !space.root.starts_with(root),
                "space root {} overlaps space {key} at {}",
                root.display(),
                space.root.display()
            );
        }
        Ok(())
    }
}

impl RegistryStore {
    pub fn add_space(&self, name: &str, root: &Path, harness_url: &str) -> Result<Space> {
        validate_space_name(name)?;
        let snapshot = self.load()?;
        ensure!(
            !snapshot.spaces.contains_key(name),
            "space {name} already exists"
        );
        let root = std::path::absolute(root)?;
        if !root.try_exists()? {
            if let Some(parent) = root.ancestors().find(|p| p.exists()) {
                snapshot.check_root(&parent.canonicalize()?.join(root.strip_prefix(parent)?))?;
            }
            fs::create_dir_all(&root)?;
        }
        let root = root.canonicalize()?;
        snapshot.check_root(&root)?;
        directory(&root.join("repos"))?;
        let harness = Uuid::now_v7();
        let kb_id = Uuid::now_v7();
        let mut space = Space {
            root,
            kinds: vec![],
            harness,
            kb: None,
        };
        let _locks = space.lock_repos([harness, kb_id])?;
        let mut rollback = Rollback::default();
        let result = (|| {
            let (repo, _) = checkout(name, &space.root, harness, harness_url, true, &mut rollback)?;
            let config = space.config()?;
            super::kinds::layout(&space.repo_path(harness), &config.kinds)?;
            space.kinds = config.kinds;
            let kb = if let Some(url) = config.kb {
                let (repo, _) = checkout(name, &space.root, kb_id, &url, false, &mut rollback)?;
                space.kb = Some(kb_id);
                Some(repo)
            } else {
                None
            };
            self.update(|reg, _| {
                ensure!(
                    !reg.spaces.contains_key(name),
                    "space {name} already exists"
                );
                reg.check_root(&space.root)?;
                reg.repos.insert(harness, repo);
                if let Some(repo) = kb {
                    reg.repos.insert(kb_id, repo);
                }
                reg.spaces.insert(name.into(), space.clone());
                Ok(space.clone())
            })
        })();
        if result.is_ok() {
            rollback.commit();
        }
        for id in [harness, kb_id] {
            if result.is_err() || (id == kb_id && space.kb.is_none()) {
                let _ = fs::remove_file(space.repo_path(id).with_added_extension("lock"));
            }
        }
        let added = result?;
        drop(_locks);
        self.initialize(name, &added)?;
        Ok(added)
    }

    /// Forgets a space. `force` also forgets its archived workspaces and the branches recorded to restore them.
    pub fn remove_space(&self, name: &str, force: bool) -> Result<Space> {
        let snapshot = self.load()?;
        let space = snapshot.spaces.get(name).context("unknown space")?;
        let ids = snapshot
            .repos
            .iter()
            .filter(|(_, r)| r.space == name)
            .map(|(id, _)| *id);
        let _locks = space.lock_repos(ids)?;
        let removed = self.update(|reg, _| {
            ensure!(
                reg.spaces
                    .get(name)
                    .is_some_and(|s| s.harness == space.harness),
                "space changed. Retry the command"
            );
            if let Some((id, w)) = reg
                .workspaces
                .iter()
                .find(|(_, w)| w.space == name && w.archived_at.is_none())
            {
                anyhow::bail!("space {name} has active workspace {id} {:?}", w.name);
            }
            let archived = reg.workspaces.values().filter(|w| w.space == name).count();
            ensure!(
                force || archived == 0,
                "space {name} has archived workspaces ({archived}). Removing it forgets their names, aliases, former folders and the branches recorded to restore them, and adding the space again does not bring them back. List them with ccm workspace ls --space {name} --archived, then pass --force to forget them"
            );
            reg.workspaces.retain(|_, w| w.space != name);
            reg.repos.retain(|_, r| r.space != name);
            reg.spaces
                .remove(name)
                .with_context(|| format!("unknown space {name}"))
        })?;
        if force && self.automations().path().try_exists()? {
            self.automations()
                .clean_orphans()
                .context("space removed but automation cleanup failed")?;
        }
        self.sync_hooks()
            .context("space removed but global hook update failed. Run ccm space sync")?;
        Ok(removed)
    }
}
