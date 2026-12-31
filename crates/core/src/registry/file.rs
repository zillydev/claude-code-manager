use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use uuid::Uuid;

use super::{Registry, Workspace};
use crate::store::json_file;
use crate::store::paths::registry_json;

pub struct RegistryStore {
    pub(super) dir: PathBuf,
    pub(super) claude_home: Option<PathBuf>,
    pub(super) agy_config: Option<PathBuf>,
    pub(super) codex_home: Option<PathBuf>,
}

/// An open todo of the workspace being archived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Held {
    Scoped,
    Claimed {
        repo: Option<String>,
        session: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveBlocker {
    pub held: Held,
    pub id: String,
    pub title: String,
}

/// What an archive may go past: `force` open todos, `pause` an enabled automation.
#[derive(Clone, Copy, Debug, Default)]
pub struct ArchiveOptions {
    pub force: bool,
    pub pause: bool,
}

#[derive(Debug)]
pub enum ArchiveResult {
    Archived(Uuid, Box<Workspace>),
    /// Open todos belong to the workspace, and nothing changed.
    Blocked(Vec<ArchiveBlocker>),
    Unsafe(Vec<super::CopyBlocker>),
    /// An automation still scheduled, which only `ArchiveOptions::pause` puts away.
    Enabled,
}

impl RegistryStore {
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: config_dir.into(),
            claude_home: None,
            agy_config: None,
            codex_home: None,
        }
    }

    pub fn load(&self) -> Result<Registry> {
        let mut registry = self.read_registry()?.unwrap_or_default();
        // Only what an untitled workspace is called rests on this, so an unreadable store names it a workspace.
        let automations = self.automations().load().unwrap_or_default().automations;
        registry.automations = automations.into_keys().collect();
        Ok(registry)
    }

    pub(super) fn read_registry(&self) -> Result<Option<Registry>> {
        let path = registry_json(&self.dir);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let registry = super::legacy::registry(&bytes)
            .with_context(|| format!("parsing {}", path.display()))?;
        registry
            .validate()
            .with_context(|| format!("invalid {} registry", path.display()))?;
        Ok(Some(registry))
    }

    /// Returns one snapshot for admission and any further checks on the same working directory.
    pub fn admit_session(&self, cwd: &Path) -> Result<(Registry, Option<Uuid>)> {
        let registry = self.load()?;
        let Some(id) = registry.session_index().session_owner(cwd) else {
            return Ok((registry, None));
        };
        ensure!(
            !registry.archiving(id)?,
            "workspace {id} is reserved for archive"
        );
        // An archive that let go since the first read shows only in a later one.
        let registry = self.load()?;
        registry.admit_workspace(id)?;
        Ok((registry, Some(id)))
    }

    pub(super) fn update<T>(
        &self,
        change: impl FnOnce(&mut Registry, &mut Rollback) -> Result<T>,
    ) -> Result<T> {
        self.update_if(|registry, rollback| change(registry, rollback).map(|value| (value, true)))
    }

    /// `update`, writing only when `change` also answers true, so a check that finds nothing to do leaves the file alone.
    pub(super) fn update_if<T>(
        &self,
        change: impl FnOnce(&mut Registry, &mut Rollback) -> Result<(T, bool)>,
    ) -> Result<T> {
        let path = registry_json(&self.dir);
        json_file::locked(&path, || {
            let mut registry = self.load()?;
            crate::todos::TodoStore::new(&self.dir).recover(&registry)?;
            let mut rollback = Rollback::default();
            let result = change(&mut registry, &mut rollback).and_then(|(value, changed)| {
                if changed {
                    registry.validate()?;
                    json_file::save(&path, &registry)?;
                    rollback.commit();
                }
                Ok(value)
            });
            if let Err(cleanup) = rollback.remove() {
                return match result {
                    Err(error) => Err(error.context(format!("rollback failed: {cleanup:#}"))),
                    Ok(_) => Err(cleanup),
                };
            }
            result
        })
    }
}

#[derive(Default)]
pub(super) struct Rollback {
    dirs: Vec<PathBuf>,
    first: Option<(PathBuf, super::Opened)>,
    pub(super) delivery: Option<PathBuf>,
}

impl Rollback {
    pub(super) fn commit(&mut self) {
        self.dirs.clear();
        self.delivery = None;
        self.first = None;
    }

    pub(super) fn first_checkout(&mut self, main: PathBuf, opened: super::Opened) {
        self.first = Some((main, opened));
    }

    pub(super) fn create(&mut self, path: &Path) -> Result<()> {
        fs::create_dir(path).with_context(|| format!("creating {}", path.display()))?;
        self.dirs.push(path.to_owned());
        Ok(())
    }

    pub(super) fn remove(&mut self) -> Result<()> {
        if let Some((main, opened)) = self.first.take() {
            // Preserve the whole workspace if the checkout has acquired work since creation.
            let dirs = std::mem::take(&mut self.dirs);
            let branch = opened.branch.context("missing first branch")?;
            ensure!(
                super::git::git(&opened.path, &["rev-parse", "HEAD"])? == opened.sha,
                "inspect {}",
                opened.path.display()
            );
            super::removal::remove_checkout(&main, &opened.path)?;
            super::copies::delete_branch(&main, &format!("refs/heads/{branch}"), &opened.sha)?;
            self.dirs = dirs;
        }
        if let Some(path) = self.delivery.take() {
            // Only unpublished workspace IDs can reach rollback, so nobody else can hold this lock.
            let _ = fs::remove_file(&path);
            let _ = fs::remove_file(path.with_added_extension("pending"));
            let _ = fs::remove_file(path.with_added_extension("lock"));
        }
        while let Some(path) = self.dirs.pop() {
            match fs::remove_dir_all(&path) {
                Ok(()) => (),
                Err(e) if e.kind() == ErrorKind::NotFound => (),
                Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
            }
        }
        Ok(())
    }
}

impl Drop for Rollback {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}
