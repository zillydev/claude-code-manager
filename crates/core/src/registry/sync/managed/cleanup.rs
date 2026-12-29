use super::{copy_additions, digest, publish, Outputs, Record};
use anyhow::{ensure, Context, Result};
use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

fn prune_empty(path: &Path) -> Result<()> {
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if !meta.is_symlink() && meta.is_dir() {
        if let Err(e) = fs::remove_dir(path) {
            if !matches!(
                e.kind(),
                io::ErrorKind::DirectoryNotEmpty | io::ErrorKind::NotFound
            ) {
                return Err(e.into());
            }
        }
    }
    Ok(())
}

impl Record {
    fn is_hook_plugin(&self) -> bool {
        matches!(self, Self::Folder { own, .. } if own.len() == 2 && own.contains(Path::new("hooks.json")) && own.contains(Path::new("plugin.json")))
    }
}

impl Outputs<'_> {
    pub fn retire_workspace_hooks(&mut self, space: &str) {
        // A failed exchange can leave a skills link pointing into the plugin.
        if !self.check
            && !self.errors.is_empty()
            && self
                .target(Path::new(".agents/skills"))
                .is_ok_and(|p| p.is_symlink())
        {
            self.current.append(&mut self.previous);
            return;
        }
        let settings = Path::new(".claude/settings.json");
        let plugin = Path::new(".agents/plugins").join(space);
        self.retire_guard(settings, settings, Path::new(".claude/ccm-guard.sh"));
        self.retire_guard(
            &plugin,
            &plugin.join("hooks.json"),
            Path::new(".agents/ccm-guard.sh"),
        );
    }

    fn retire_guard(&mut self, registration: &Path, hooks: &Path, script: &Path) {
        if let Some(record) = self.previous.remove(registration) {
            self.discard(registration.to_owned(), record);
        }
        let Some(record) = self.previous.remove(script) else {
            return;
        };
        // An interrupted installation can leave only the script tracked. Require the hook to be gone.
        let gone = self.target(hooks).is_ok_and(|p| {
            p.symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        });
        if self.current.contains_key(registration) || !gone {
            self.errors.push(format!(
                "keeping {} for {}",
                script.display(),
                hooks.display()
            ));
            self.current.insert(script.to_owned(), record);
        } else {
            self.discard(script.to_owned(), record);
        }
    }

    pub(super) fn discard(&mut self, rel: PathBuf, record: Record) {
        if let Err(err) = self.remove(&rel, &record) {
            self.errors
                .push(format!("{}: {err:#}", self.root.join(&rel).display()));
            self.current.insert(rel, record);
        }
    }

    fn remove(&self, rel: &Path, record: &Record) -> Result<()> {
        let dest = self.target(rel)?;
        let actual = digest(&dest)?;
        if actual.is_none() {
            ensure!(!self.check, "stale generated output");
        } else if rel.parent() == Some(Path::new(".agents/plugins")) && record.is_hook_plugin() {
            self.remove_plugin(&dest, record)?;
        } else {
            ensure!(record.holds(&dest)?, "preserving modified file");
            ensure!(!self.check, "stale generated output");
            let added = record.added(&dest)?;
            if !added.is_empty() {
                let stage = tempfile::Builder::new()
                    .prefix(".ccm-")
                    .tempdir_in(dest.parent().context("missing parent")?)?;
                let src = stage.path().join("new");
                fs::create_dir(&src)?;
                copy_additions(&dest, &src, &added)?;
                ensure!(digest(&dest)? == actual, "file changed during sync");
                publish(&src, &dest, true)?;
            } else if dest.is_symlink() || dest.is_file() {
                fs::remove_file(dest)?;
            } else {
                fs::remove_dir_all(dest)?;
            }
        }
        self.prune(rel)
    }

    fn remove_plugin(&self, dir: &Path, record: &Record) -> Result<()> {
        ensure!(
            dir.symlink_metadata()?.is_dir(),
            "preserving modified plugin"
        );
        let hooks = dir.join("hooks.json");
        let manifest = dir.join("plugin.json");
        let registered = hooks.is_symlink() || hooks.try_exists()?;
        let listed = manifest.is_symlink() || manifest.try_exists()?;
        if registered {
            ensure!(
                record.holds(dir)?,
                "preserving modified hooks.json or plugin.json"
            );
        } else if listed {
            // Without hooks.json the folder digest cannot verify the surviving manifest.
            let name = dir
                .file_name()
                .context("missing plugin name")?
                .to_string_lossy();
            let expected = serde_json::to_vec_pretty(&serde_json::json!({"name":name}))?;
            let meta = manifest.symlink_metadata()?;
            ensure!(
                meta.is_file()
                    && meta.permissions().mode() & 0o100 == 0
                    && fs::read(&manifest)? == expected,
                "preserving modified plugin.json"
            );
        }
        ensure!(!self.check, "stale generated output");
        if registered {
            fs::remove_file(hooks)?;
        }
        if listed {
            fs::remove_file(manifest)?;
        }
        prune_empty(dir)
    }

    fn prune(&self, rel: &Path) -> Result<()> {
        for client in [".agents", ".claude"] {
            if rel.starts_with(client) && rel != Path::new(client) {
                let dir = self.root.join(client);
                prune_empty(&dir.join("rules"))?;
                if client == ".agents" {
                    prune_empty(&dir.join("plugins"))?;
                }
                prune_empty(&dir)?;
            }
        }
        Ok(())
    }
}
