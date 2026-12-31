use super::{copy_additions, digest, disposable, exchange, Outputs, Record, STAGE};
use anyhow::{ensure, Context, Result};
use std::{
    collections::BTreeSet,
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

fn drop_disposable(dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if disposable(&entry.file_name()) {
            if entry.file_type()?.is_dir() {
                fs::remove_dir_all(entry.path())?;
            } else {
                fs::remove_file(entry.path())?;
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
            self.remove_plugin(rel, &dest, record)?;
        } else {
            ensure!(record.holds(&dest)?, "preserving modified file");
            ensure!(!self.check, "stale generated output");
            let added = record.added(&dest)?;
            if !added.is_empty() {
                let stage = tempfile::Builder::new()
                    .prefix(STAGE)
                    .tempdir_in(dest.parent().context("missing parent")?)?;
                let src = stage.path().join("new");
                fs::create_dir(&src)?;
                copy_additions(&dest, &src, &added)?;
                exchange(&src, &self.unchanged(rel, &actual)?, &actual)?;
            } else {
                // Older state holds one hash for a folder too, so what is in it is listed before the last check.
                let listed = match record {
                    Record::Whole(_) => Record::of(&dest)?,
                    folder => folder.clone(),
                };
                let dest = self.unchanged(rel, &actual)?;
                match listed {
                    Record::Whole(_) => fs::remove_file(dest)?,
                    Record::Folder { own, .. } => self.remove_own(rel, &own)?,
                }
            }
        }
        self.prune(rel)
    }

    /// Removes only what was delivered in a folder, so a file that appears meanwhile stays.
    fn remove_own(&self, rel: &Path, own: &BTreeSet<PathBuf>) -> Result<()> {
        let mut dirs = Vec::new();
        for name in own {
            let path = self.target(&rel.join(name))?;
            match path.symlink_metadata() {
                Ok(meta) if meta.is_dir() => dirs.push(name),
                Ok(_) => fs::remove_file(path)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
        }
        // A folder sorts before everything in it.
        for name in dirs.into_iter().rev() {
            let dir = self.target(&rel.join(name))?;
            drop_disposable(&dir)?;
            prune_empty(&dir)?;
        }
        let dest = self.target(rel)?;
        drop_disposable(&dest)?;
        prune_empty(&dest)?;
        ensure!(
            dest.symlink_metadata().is_err(),
            "keeping files added during sync"
        );
        Ok(())
    }

    fn remove_plugin(&self, rel: &Path, dir: &Path, record: &Record) -> Result<()> {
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
            fs::remove_file(self.target(&rel.join("hooks.json"))?)?;
        }
        if listed {
            fs::remove_file(self.target(&rel.join("plugin.json"))?)?;
        }
        prune_empty(dir)
    }

    fn prune(&self, rel: &Path) -> Result<()> {
        for client in [".agents", ".claude"] {
            if rel.starts_with(client) && rel != Path::new(client) {
                let dir = Path::new(client);
                prune_empty(&self.target(&dir.join("rules"))?)?;
                if client == ".agents" {
                    prune_empty(&self.target(&dir.join("plugins"))?)?;
                }
                prune_empty(&self.target(dir)?)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{records, Outputs, Record};
    use std::{
        fs,
        os::unix::fs::{symlink, PermissionsExt},
        path::{Path, PathBuf},
    };

    const SKILLS: &str = ".agents/skills";

    fn deliver(root: &Path, state: &Path) {
        Outputs::apply(root, state, false, |out| {
            out.generate(SKILLS, |dst| {
                fs::create_dir_all(dst.join("a/deep"))?;
                fs::write(dst.join("a/SKILL.md"), "a")?;
                fs::write(dst.join("a/deep/notes"), "deep")?;
                fs::create_dir(dst.join("b"))?;
                Ok(symlink("../a/SKILL.md", dst.join("b/SKILL.md"))?)
            });
        })
        .unwrap();
    }

    fn sandbox() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let state = root.join("delivery.json");
        deliver(&root, &state);
        (tmp, root, state)
    }

    #[test]
    fn a_stale_folder_goes_with_its_caches_whichever_way_it_was_recorded() {
        for whole in [false, true] {
            let (_tmp, root, state) = sandbox();
            let skills = root.join(SKILLS);
            if whole {
                let Record::Folder { hash, .. } = Record::of(&skills).unwrap() else {
                    panic!("a folder lists what it holds")
                };
                fs::write(&state, serde_json::json!({ SKILLS: hash }).to_string()).unwrap();
            }
            fs::write(skills.join(".DS_Store"), "").unwrap();
            fs::create_dir(skills.join("a/__pycache__")).unwrap();
            fs::write(skills.join("a/__pycache__/x.pyc"), "").unwrap();
            Outputs::apply(&root, &state, false, |_| {}).unwrap();
            assert!(!root.join(".agents").exists() && !state.exists());
        }
    }

    #[test]
    fn a_file_added_while_a_stale_folder_is_removed_stays() {
        let (_tmp, root, state) = sandbox();
        let skills = root.join(SKILLS);
        let Record::Folder { own, .. } = Record::of(&skills).unwrap() else {
            panic!("a folder lists what it holds")
        };
        Outputs::apply(&root, &state, false, |out| {
            fs::write(skills.join("a/deep/mine"), "keep").unwrap();
            let error = out.remove_own(Path::new(SKILLS), &own).unwrap_err();
            assert_eq!(error.to_string(), "keeping files added during sync");
            out.previous.clear();
        })
        .unwrap();
        assert_eq!(fs::read(skills.join("a/deep/mine")).unwrap(), b"keep");
        assert!(!skills.join("a/deep/notes").exists() && !skills.join("b").exists());
    }

    #[test]
    fn nothing_is_removed_through_a_parent_that_became_a_link() {
        let (_tmp, root, state) = sandbox();
        let Record::Folder { own, .. } = Record::of(&root.join(SKILLS)).unwrap() else {
            panic!("a folder lists what it holds")
        };
        let away = root.join("away");
        let error = Outputs::apply(&root, &state, false, |out| {
            let actual = super::digest(&root.join(SKILLS)).unwrap();
            assert!(out.unchanged(Path::new(SKILLS), &actual).is_ok());
            fs::rename(root.join(".agents"), &away).unwrap();
            symlink(&away, root.join(".agents")).unwrap();
            for error in [
                out.unchanged(Path::new(SKILLS), &actual).unwrap_err(),
                out.remove_own(Path::new(SKILLS), &own).unwrap_err(),
                out.prune(Path::new(SKILLS)).unwrap_err(),
            ] {
                assert!(error.to_string().contains("refusing symlink"), "{error}");
            }
        })
        .unwrap_err();
        assert!(error.to_string().contains("refusing symlink"), "{error}");
        assert_eq!(fs::read(away.join("skills/a/SKILL.md")).unwrap(), b"a");
        assert_eq!(records(&state).unwrap().len(), 1, "still tracked");
    }

    #[test]
    fn an_exchange_gives_back_a_target_that_changed_after_its_last_check() {
        let (_tmp, root, _) = sandbox();
        let (skills, src) = (root.join(SKILLS), root.join("new"));
        let actual = super::digest(&skills).unwrap();
        fs::create_dir(&src).unwrap();
        fs::write(skills.join("mine"), "keep").unwrap();
        assert!(super::exchange(&src, &skills, &actual).is_err());
        assert_eq!(fs::read(skills.join("mine")).unwrap(), b"keep");
        fs::remove_file(skills.join("mine")).unwrap();
        super::exchange(&src, &skills, &actual).unwrap();
        assert!(!skills.join("a").exists() && src.join("a/SKILL.md").is_file());
    }

    #[test]
    fn an_exchange_gives_back_a_target_it_can_no_longer_read() {
        let (_tmp, root, _) = sandbox();
        let (skills, src) = (root.join(SKILLS), root.join("new"));
        let actual = super::digest(&skills).unwrap();
        fs::create_dir(&src).unwrap();
        let mine = skills.join("mine");
        fs::write(&mine, "keep").unwrap();
        fs::set_permissions(&mine, fs::Permissions::from_mode(0o000)).unwrap();
        let result = super::exchange(&src, &skills, &actual);
        for dir in [&skills, &src] {
            if dir.join("mine").exists() {
                fs::set_permissions(dir.join("mine"), fs::Permissions::from_mode(0o600)).unwrap();
            }
        }
        assert!(result.is_err());
        assert_eq!(fs::read(&mine).unwrap(), b"keep");
        assert_eq!(fs::read(skills.join("a/SKILL.md")).unwrap(), b"a");
        assert_eq!(fs::read_dir(&src).unwrap().count(), 0);
    }
}
