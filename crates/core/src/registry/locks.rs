use super::Space;
use anyhow::{ensure, Context, Result};
use std::{
    fs::{File, OpenOptions},
    path::Path,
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

impl Space {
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
