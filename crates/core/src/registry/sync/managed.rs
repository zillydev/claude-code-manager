mod cleanup;

use crate::store::json_file;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{CString, OsStr},
    fs, io,
    os::unix::{
        ffi::OsStrExt,
        fs::{symlink, PermissionsExt},
    },
    path::{Component, Path, PathBuf},
};

/// How the temporary folders that outputs are staged in start.
const STAGE: &str = ".ccm-";
/// The folders in a space, a workspace or a client's home that outputs are staged in, beside the root itself.
const PARENTS: [&str; 7] = [
    ".agents",
    ".agents/plugins",
    ".agents/rules",
    ".claude",
    ".claude/rules",
    ".opencode",
    ".opencode/plugins",
];

/// Staging folders a killed sync left in `root`.
pub(super) fn strays(root: &Path) -> Vec<PathBuf> {
    let Ok(root) = root.canonicalize() else {
        return Vec::new();
    };
    let dirs = PARENTS.iter().map(|dir| root.join(dir));
    let mut found: Vec<_> = std::iter::once(root.clone())
        .chain(dirs.filter(|dir| dir.canonicalize().is_ok_and(|path| path == *dir)))
        .filter_map(|dir| fs::read_dir(dir).ok())
        .flat_map(|entries| entries.flatten())
        .filter(|e| e.file_name().as_bytes().starts_with(STAGE.as_bytes()))
        .filter(|e| e.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|e| e.path())
        .collect();
    found.sort();
    found
}

type Records = BTreeMap<PathBuf, Record>;

/// Files Python and Finder leave in any folder they touch.
pub(super) fn disposable(name: &OsStr) -> bool {
    name == "__pycache__"
        || name == ".DS_Store"
        || Path::new(name).extension().is_some_and(|x| x == "pyc")
}

/// What was delivered at a path. A folder's own contents are listed, which tells files added to it apart.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum Record {
    Whole(String),
    Folder {
        hash: String,
        own: BTreeSet<PathBuf>,
    },
}

impl Record {
    fn of(path: &Path) -> Result<Self> {
        let hash = digest(path)?.context("missing staged output")?;
        if path.is_symlink() || !path.is_dir() {
            return Ok(Self::Whole(hash));
        }
        let mut own = BTreeSet::new();
        contents(path, Path::new(""), &mut |rel| own.insert(rel.to_owned()))?;
        Ok(Self::Folder { hash, own })
    }

    /// Whether `path` still holds what was delivered, whatever was added to it.
    fn holds(&self, path: &Path) -> Result<bool> {
        let (hash, own) = match self {
            Self::Whole(hash) => (hash, None),
            Self::Folder { hash, own } => (hash, Some(own)),
        };
        Ok(digest_of(path, own)?.as_ref() == Some(hash))
    }

    /// The topmost paths in `path` that were not delivered.
    fn added(&self, path: &Path) -> Result<Vec<PathBuf>> {
        let mut found = Vec::new();
        if let Self::Folder { own, .. } = self {
            contents(path, Path::new(""), &mut |rel| {
                let listed = own.contains(rel);
                if !listed {
                    found.push(rel.to_owned());
                }
                listed
            })?;
        }
        Ok(found)
    }
}

/// Calls `enter` with each path under `dir`, and goes into the folders it answers true for.
fn contents(dir: &Path, rel: &Path, enter: &mut impl FnMut(&Path) -> bool) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let rel = rel.join(entry.file_name());
        if !disposable(&entry.file_name()) && enter(&rel) && entry.file_type()?.is_dir() {
            contents(&entry.path(), &rel, enter)?;
        }
    }
    Ok(())
}

fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    if src.is_symlink() {
        symlink(fs::read_link(src)?, dst)?;
    } else if src.is_dir() {
        fs::create_dir(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_tree(&entry.path(), &dst.join(entry.file_name()))?;
        }
    } else {
        fs::copy(src, dst)?;
    }
    Ok(())
}

fn copy_additions(dst: &Path, stage: &Path, added: &[PathBuf]) -> Result<()> {
    for rel in added {
        let to = stage.join(rel);
        fs::create_dir_all(to.parent().context("missing parent")?)?;
        copy_tree(&dst.join(rel), &to)?;
    }
    Ok(())
}

fn digest(path: &Path) -> Result<Option<String>> {
    digest_of(path, None)
}

/// The digest of `path`, as if a folder held only the paths in `own`.
fn digest_of(path: &Path, own: Option<&BTreeSet<PathBuf>>) -> Result<Option<String>> {
    fn visit(
        path: &Path,
        rel: &Path,
        sum: &mut Sha256,
        own: Option<&BTreeSet<PathBuf>>,
    ) -> Result<()> {
        let meta = path.symlink_metadata()?;
        // File type and Git's owner-execute bit are independent of group and other access.
        sum.update((meta.permissions().mode() & 0o170100).to_le_bytes());
        if meta.is_symlink() {
            sum.update(fs::read_link(path)?.as_os_str().as_bytes());
        } else if meta.is_file() {
            sum.update(Sha256::digest(fs::read(path)?));
        } else {
            ensure!(meta.is_dir(), "unsupported file {}", path.display());
            let names = fs::read_dir(path)?
                .map(|e| e.map(|e| e.file_name()))
                .collect::<io::Result<BTreeSet<_>>>()?;
            for name in names {
                let rel = rel.join(&name);
                if disposable(&name) || own.is_some_and(|own| !own.contains(&rel)) {
                    continue;
                }
                sum.update(Sha256::digest(name.as_bytes()));
                let mut child = Sha256::new();
                visit(&path.join(name), &rel, &mut child, own)?;
                sum.update(child.finalize());
            }
        }
        Ok(())
    }
    if let Err(e) = path.symlink_metadata() {
        if e.kind() == io::ErrorKind::NotFound {
            return Ok(None);
        }
        return Err(e.into());
    }
    let mut sum = Sha256::new();
    visit(path, Path::new(""), &mut sum, own)?;
    Ok(Some(format!("{:x}", sum.finalize())))
}

fn publish(src: &Path, dst: &Path, replace: bool) -> Result<()> {
    let src = CString::new(src.as_os_str().as_bytes())?;
    let dst = CString::new(dst.as_os_str().as_bytes())?;
    // Exchange keeps a complete skills directory visible while clients discover skills.
    #[cfg(target_os = "macos")]
    let rc = unsafe {
        libc::renamex_np(
            src.as_ptr(),
            dst.as_ptr(),
            if replace {
                libc::RENAME_SWAP
            } else {
                libc::RENAME_EXCL
            },
        )
    };
    #[cfg(target_os = "linux")]
    let rc = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            src.as_ptr(),
            libc::AT_FDCWD,
            dst.as_ptr(),
            if replace {
                libc::RENAME_EXCHANGE
            } else {
                libc::RENAME_NOREPLACE
            },
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}

/// Puts `src` where `dst` holds `actual`, or changes nothing when `dst` no longer does.
fn exchange(src: &Path, dst: &Path, actual: &Option<String>) -> Result<()> {
    publish(src, dst, actual.is_some())?;
    // The exchange took out whatever was there, a file added a moment ago included, readable or not.
    if actual.is_some() && !digest(src).is_ok_and(|taken| taken == *actual) {
        publish(src, dst, true)?;
        anyhow::bail!("file changed during sync");
    }
    Ok(())
}

fn records(path: &Path) -> Result<Records> {
    match fs::read(path) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Records::new()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(feature = "testkit")]
pub fn record_outputs(root: &Path, state: &Path, paths: &[&str]) -> Result<()> {
    let mut owned = records(state)?;
    for path in paths {
        owned.insert(PathBuf::from(path), Record::of(&root.join(path))?);
    }
    json_file::save(state, &owned)
}

pub(super) struct Outputs<'a> {
    root: &'a Path,
    check: bool,
    sidecar: PathBuf,
    pending: Records,
    previous: Records,
    current: Records,
    errors: Vec<String>,
}

impl<'a> Outputs<'a> {
    pub fn apply(
        root: &'a Path,
        state: &Path,
        check: bool,
        build: impl FnOnce(&mut Self),
    ) -> Result<()> {
        ensure!(
            root.is_dir() && root.canonicalize()? == root,
            "missing or redirected folder {}",
            root.display()
        );
        let run = || {
            let sidecar = state.with_added_extension("pending");
            let mut out = Self {
                root,
                pending: records(&sidecar)?,
                sidecar,
                previous: records(state)?,
                check,
                current: Records::new(),
                errors: vec![],
            };
            if !out.pending.is_empty() {
                out.recover(state)?;
            }
            build(&mut out);
            while let Some((rel, record)) = out.previous.pop_first() {
                out.discard(rel, record);
            }
            if !check {
                out.save(state)?;
            }
            ensure!(out.errors.is_empty(), "{}", out.errors.join("\n"));
            Ok(())
        };
        if check {
            run()
        } else {
            json_file::locked(state, run)
        }
    }

    fn save(&self, state: &Path) -> Result<()> {
        if self.current.is_empty() {
            if state.try_exists()? {
                fs::remove_file(state)?;
            }
        } else {
            let bytes = serde_json::to_vec_pretty(&self.current)?;
            if fs::read(state).ok().as_ref() != Some(&bytes) {
                json_file::write_atomic(state, &bytes)?;
            }
        }
        if self.sidecar.try_exists()? {
            fs::remove_file(&self.sidecar)?;
        }
        Ok(())
    }

    fn recover(&mut self, state: &Path) -> Result<()> {
        let mut changed = false;
        for (rel, record) in &self.pending {
            if !self.previous.contains_key(rel) || record.holds(&self.target(rel)?)? {
                self.previous.insert(rel.clone(), record.clone());
                changed = true;
            }
        }
        // A second interruption can replace the pending hash before the next publish.
        if changed && !self.check {
            json_file::save(state, &self.previous)?;
        }
        Ok(())
    }

    fn target(&self, rel: &Path) -> Result<PathBuf> {
        ensure!(
            rel.components().all(|c| matches!(c, Component::Normal(_)))
                && !rel.as_os_str().is_empty(),
            "invalid output path"
        );
        let mut parent = self.root.to_owned();
        for part in rel.parent().context("missing parent")?.components() {
            parent.push(part);
            ensure!(
                !parent.is_symlink(),
                "refusing symlink {}",
                parent.display()
            );
        }
        Ok(self.root.join(rel))
    }

    /// The path of `rel`, once more right before a change to it: still `actual`, and below no link.
    fn unchanged(&self, rel: &Path, actual: &Option<String>) -> Result<PathBuf> {
        ensure!(
            digest(&self.target(rel)?)? == *actual,
            "file changed during sync"
        );
        self.target(rel)
    }

    pub fn copy_text_in(&mut self, staging: &Path, rel: &Path, text: String) {
        self.generate_in(staging, rel, |dst| Ok(fs::write(dst, text)?));
    }

    pub fn copy_text(&mut self, rel: &Path, text: String) {
        self.generate(rel, |dst| Ok(fs::write(dst, text)?));
    }

    pub fn script(&mut self, rel: impl AsRef<Path>, text: String) {
        self.generate(rel, |dst| {
            fs::write(dst, text)?;
            Ok(fs::set_permissions(dst, fs::Permissions::from_mode(0o700))?)
        });
    }

    pub fn generate(&mut self, rel: impl AsRef<Path>, write: impl FnOnce(&Path) -> Result<()>) {
        self.generate_in(self.root, rel.as_ref(), write);
    }

    pub fn generate_in(
        &mut self,
        staging: &Path,
        rel: &Path,
        write: impl FnOnce(&Path) -> Result<()>,
    ) {
        let old = self.previous.remove(rel);
        let result = (|| -> Result<Record> {
            let dst = self.target(rel)?;
            let actual = digest(&dst)?;
            let stage = if self.check {
                tempfile::tempdir()?
            } else {
                tempfile::Builder::new().prefix(STAGE).tempdir_in(staging)?
            };
            let src = stage.path().join("new");
            write(&src)?;
            let new = Record::of(&src)?;
            let intact = match &old {
                Some(old) => actual.is_some() && old.holds(&dst)?,
                None => false,
            };
            // What the harness no longer has would otherwise pass for a file somebody added.
            let dropped = match (&old, &new) {
                (Some(Record::Folder { own: old, .. }), Record::Folder { own, .. }) => {
                    !old.is_subset(own)
                }
                _ => false,
            };
            let added = match &old {
                Some(old) if intact => old.added(&dst)?,
                _ => vec![],
            };
            if let Record::Folder { own, .. } = &new {
                for path in &added {
                    ensure!(
                        !own.contains(path),
                        "preserving {}, which the harness also supplies",
                        path.display()
                    );
                }
            }
            if dropped || !new.holds(&dst)? {
                ensure!(
                    actual.is_none() || intact,
                    "preserving an unmanaged or modified file"
                );
                ensure!(!self.check, "missing or stale generated output");
                let parent = self.target(rel)?;
                fs::create_dir_all(parent.parent().context("missing parent")?)?;
                copy_additions(&dst, &src, &added)?;
                self.pending.insert(rel.to_owned(), new.clone());
                json_file::save(&self.sidecar, &self.pending)?;
                exchange(&src, &self.unchanged(rel, &actual)?, &actual)?;
            }
            Ok(new)
        })();
        match result {
            Ok(record) => {
                self.current.insert(rel.into(), record);
            }
            Err(e) => {
                self.errors
                    .push(format!("{}: {e:#}", self.root.join(rel).display()));
                if let Some(record) = old {
                    self.current.insert(rel.into(), record);
                }
            }
        }
    }

    pub fn link(&mut self, rel: impl AsRef<Path>, target: impl AsRef<Path>) {
        self.generate(rel, |dst| Ok(symlink(target, dst)?));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_outputs_never_recreate_their_parents() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let state = root.join("delivery.json");
        let path = Path::new(".agents/rules/sample.md");
        Outputs::apply(&root, &state, false, |out| {
            out.copy_text(path, "body".into())
        })
        .unwrap();
        fs::remove_dir_all(root.join(".agents")).unwrap();
        for check in [true, false] {
            let result = Outputs::apply(&root, &state, check, |out| {
                assert_eq!(out.target(path).unwrap(), root.join(path));
                assert!(!root.join(".agents").exists());
            });
            assert_eq!(result.is_err(), check);
            assert!(!root.join(".agents").exists());
        }
        assert!(!state.exists());
    }

    #[test]
    fn a_redirected_plugin_parent_blocks_guard_removal_until_repaired() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let state = root.join("delivery.json");
        let script = ".agents/ccm-guard.sh";
        let plugin = ".agents/plugins/dev";
        Outputs::apply(&root, &state, false, |out| {
            out.script(script, "guard".into());
            out.generate(plugin, |dst| {
                fs::create_dir(dst)?;
                fs::write(dst.join("hooks.json"), "hook")?;
                fs::write(dst.join("plugin.json"), "manifest")?;
                Ok(())
            });
        })
        .unwrap();
        let plugins = root.join(".agents/plugins");
        let away = root.join("away");
        fs::rename(&plugins, &away).unwrap();
        symlink(&away, &plugins).unwrap();
        let sync = || {
            Outputs::apply(&root, &state, false, |out| {
                out.retire_workspace_hooks("dev")
            })
        };
        assert!(sync().unwrap_err().to_string().contains("refusing symlink"));
        assert!(plugins.is_symlink());
        assert_eq!(fs::read(away.join("dev/hooks.json")).unwrap(), b"hook");
        assert_eq!(fs::read(root.join(script)).unwrap(), b"guard");
        assert_eq!(records(&state).unwrap().len(), 2);
        fs::remove_file(&plugins).unwrap();
        fs::rename(away, plugins).unwrap();
        sync().unwrap();
        assert!(!root.join(".agents").exists());
    }

    fn interrupt(root: &Path, state: &Path, name: &str) {
        let stopped = std::panic::catch_unwind(|| {
            Outputs::apply(root, state, false, |out| {
                out.copy_text(Path::new(name), "interrupted".into());
                assert_eq!(fs::read_to_string(root.join(name)).unwrap(), "interrupted");
                panic!("stop after publish");
            })
            .unwrap();
        });
        assert!(stopped.is_err());
        assert_eq!(fs::read_to_string(root.join(name)).unwrap(), "interrupted");
    }

    #[test]
    fn interrupted_publish_can_be_replaced_or_removed_by_a_different_build() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let state = root.join("delivery.json");
        let write = |body: &str| {
            Outputs::apply(&root, &state, false, |out| {
                out.copy_text(Path::new("rule"), body.into());
            })
            .unwrap()
        };
        write("first");
        interrupt(&root, &state, "rule");
        write("different");
        assert_eq!(fs::read_to_string(root.join("rule")).unwrap(), "different");
        interrupt(&root, &state, "rule");
        interrupt(&root, &state, "orphan");
        Outputs::apply(&root, &state, false, |_| {}).unwrap();
        assert!(!root.join("rule").exists() && !root.join("orphan").exists());
        assert!(!state.with_added_extension("pending").exists());
    }

    #[test]
    fn pending_hash_does_not_disown_an_unpublished_target_or_claim_a_user_edit() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let state = root.join("delivery.json");
        let rule = root.join("rule");
        let write = |body: &str| {
            Outputs::apply(&root, &state, false, |out| {
                out.copy_text(Path::new("rule"), body.into());
            })
        };
        write("first").unwrap();
        json_file::save(
            &state.with_added_extension("pending"),
            &serde_json::json!({"rule":"not yet published"}),
        )
        .unwrap();
        write("second").unwrap();
        interrupt(&root, &state, "rule");
        fs::write(&rule, "mine").unwrap();
        assert!(write("third").is_err());
        assert_eq!(fs::read_to_string(&rule).unwrap(), "mine");
    }

    #[test]
    fn a_failed_skill_exchange_keeps_the_plugin_until_a_successful_retry() {
        use crate::registry::{testkit, RegistryStore};
        let tmp = tempfile::tempdir().unwrap();
        let store = RegistryStore::new(tmp.path().join("config"));
        let space = testkit::space(&store, "dev", &tmp.path().join("dev")).unwrap();
        let (id, w) = store.create("dev", "demo", &[]).unwrap();
        let plugin = ".agents/plugins/dev";
        let skills = w.path.join(".agents/skills");
        Outputs::apply(&w.path, &store.state(id), false, |out| {
            out.generate(plugin, |dst| {
                fs::create_dir_all(dst.join("skills"))?;
                fs::write(dst.join("skills/example"), "original")?;
                fs::create_dir(dst.join("rules"))?;
                fs::write(dst.join("rules/AGENTS.md"), "space")?;
                Ok(())
            });
            out.link(".agents/skills", "plugins/dev/skills");
            out.link(".claude/skills", "../.agents/plugins/dev/skills");
            out.copy_text(Path::new(".claude/rules/sample.md"), "kind".into());
            out.copy_text(Path::new(".agents/rules/app.md"), "repo".into());
        })
        .unwrap();
        let src = space.repo_path(space.harness).join("skills");
        fs::create_dir(&src).unwrap();
        symlink(w.path.join("AGENTS.md"), src.join("example")).unwrap();
        assert!(store.refresh(id).is_err());
        assert!(skills.is_symlink());
        assert_eq!(fs::read(skills.join("example")).unwrap(), b"original");
        fs::remove_file(src.join("example")).unwrap();
        fs::write(src.join("example"), "updated").unwrap();
        store.refresh(id).unwrap();
        assert!(skills.symlink_metadata().unwrap().is_dir());
        assert_eq!(fs::read(skills.join("example")).unwrap(), b"updated");
        for stale in [
            ".agents/plugins/dev/skills",
            ".agents/plugins/dev/rules",
            ".claude/skills",
            ".claude/rules/sample.md",
            ".agents/rules/app.md",
        ] {
            assert!(w.path.join(stale).symlink_metadata().is_err(), "{stale}");
        }
    }

    #[test]
    fn session_start_leaves_interrupted_delivery_for_sync() {
        use crate::registry::{testkit, RegistryStore};
        let tmp = tempfile::tempdir().unwrap();
        let store = RegistryStore::new(tmp.path().join("config"));
        let space = testkit::space(&store, "dev", &tmp.path().join("dev")).unwrap();
        let source = space.repo_path(space.harness).join("rules.md");
        fs::write(&source, "first").unwrap();
        let (id, w) = store.create("dev", "demo", &[]).unwrap();
        let state = store.state(id);
        let name = ".claude/ccm-guard.sh";
        interrupt(&w.path, &state, name);
        fs::write(&source, "latest").unwrap();
        assert!(state.with_added_extension("pending").exists());
        assert!(store
            .session_context(crate::registry::guard::Client::Agy, &w.path)
            .unwrap()
            .unwrap()
            .contains("latest"));
        assert_eq!(
            fs::read_to_string(w.path.join(name)).unwrap(),
            "interrupted"
        );
        assert!(state.with_added_extension("pending").exists());
        store.refresh(id).unwrap();
        assert!(!w.path.join(name).exists());
        assert!(!w.path.join(".claude").exists());
        assert!(!state.with_added_extension("pending").exists());
    }
}
