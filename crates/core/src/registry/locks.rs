use super::{Registry, RegistryStore, Space};
use anyhow::{ensure, Context, Result};
use std::{
    fs::{File, OpenOptions, TryLockError},
    io::ErrorKind,
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) fn lock(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.lock()
        .with_context(|| format!("locking {}", path.display()))?;
    Ok(file)
}

/// Keeps every host out of a workspace while it is archived, whichever daemon runs by then. The kernel lets go of it with
/// the process that archives.
#[derive(Debug)]
pub struct ArchiveLease {
    pub(super) id: Uuid,
    _held: File,
}

impl RegistryStore {
    /// Take it before asking the daemon whether the workspace is idle, so a daemon that replaces that one still sees it.
    pub fn lease_archive(&self, id: Uuid) -> Result<ArchiveLease> {
        let (_, space) = self.location(id)?;
        let _held = lock(&space.archive_lease(id))?;
        Ok(ArchiveLease { id, _held })
    }

    /// Whether a live process holds the archive lease of `id`.
    pub fn archiving(&self, id: Uuid) -> Result<bool> {
        self.load()?.archiving(id)
    }
}

impl Registry {
    pub(super) fn archiving(&self, id: Uuid) -> Result<bool> {
        let w = self.workspaces.get(&id).context("unknown workspace")?;
        let path = self.spaces[&w.space].archive_lease(id);
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e).with_context(|| format!("opening {}", path.display())),
        };
        match file.try_lock_shared() {
            Ok(()) => Ok(false),
            Err(TryLockError::WouldBlock) => Ok(true),
            Err(TryLockError::Error(e)) => {
                Err(e).with_context(|| format!("checking {}", path.display()))
            }
        }
    }
}

impl Space {
    fn archive_lease(&self, id: Uuid) -> PathBuf {
        self.root.join("w").join(format!("{id}.archive.lock"))
    }

    pub(super) fn lock_repos(&self, ids: impl IntoIterator<Item = Uuid>) -> Result<Vec<File>> {
        let ids = ids.into_iter().collect::<std::collections::BTreeSet<_>>();
        ids.into_iter()
            .map(|id| lock(&self.repo_path(id).with_added_extension("lock")))
            .collect()
    }
    pub(super) fn lock_workspace(&self, id: Uuid, resuming: Option<&str>) -> Result<File> {
        let root = self.root.join("w");
        let guard = lock(&root.join(format!("{id}.lock")))?;
        for (operation, command) in [
            (
                "land",
                "repo land <dir> -m <message> (or ccm kb land for the kb)",
            ),
            ("restore", "workspace unarchive <id>"),
            ("rm", "repo rm <dir>"),
        ] {
            let pending = root.join(format!("{id}.{operation}.json"));
            ensure!(
                resuming == Some(operation) || !pending.try_exists()?,
                "unfinished operation in {}. Retry ccm {command} first",
                pending.display()
            );
        }
        Ok(guard)
    }
}
