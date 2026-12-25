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
    Folder { hash: String, own: BTreeSet<PathBuf> },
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
    // Exchange keeps a complete plugin visible to clients walking the directory during a sync.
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

fn records(path: &Path) -> Result<Records> {
    match fs::read(path) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Records::new()),
        Err(e) => Err(e.into()),
    }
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
    pub fn interrupted(state: &Path) -> bool {
        state.with_added_extension("pending").exists()
    }

    pub fn apply(
        root: &'a Path,
        state: &Path,
        check: bool,
        build: impl FnOnce(&mut Self),
    ) -> Result<()> {
        Self::run(root, state, check, false, build)
    }

    pub fn apply_rules(root: &'a Path, state: &Path, build: impl FnOnce(&mut Self)) -> Result<()> {
        Self::run(root, state, false, true, build)
    }

    fn run(
        root: &'a Path,
        state: &Path,
        check: bool,
        rules_only: bool,
        build: impl FnOnce(&mut Self),
    ) -> Result<()> {
        ensure!(
            root.is_dir() && root.canonicalize()? == root,
            "missing or redirected folder {}",
            root.display()
        );
        let run = || {
            let sidecar = state.with_added_extension("pending");
            // Only a full delivery can finish an interrupted change of type.
            if rules_only && sidecar.try_exists()? {
                return Ok(());
            }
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
            if rules_only {
                out.keep_other_outputs();
            }
            build(&mut out);
            for (rel, record) in std::mem::take(&mut out.previous) {
                if let Err(err) = out.remove(&rel, &record) {
                    out.errors
                        .push(format!("{}: {err:#}", root.join(&rel).display()));
                    out.current.insert(rel, record);
                }
            }
            let bytes = serde_json::to_vec_pretty(&out.current)?;
            if !check && fs::read(state).ok().as_ref() != Some(&bytes) {
                json_file::write_atomic(state, &bytes)?;
            }
            if !check && out.sidecar.try_exists()? {
                fs::remove_file(&out.sidecar)?;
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

    fn keep_other_outputs(&mut self) {
        self.previous.retain(|path, record| {
            if path.starts_with(".agents/rules") {
                return true;
            }
            self.current.insert(path.clone(), record.clone());
            false
        });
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
            if !self.check && !parent.try_exists()? {
                fs::create_dir(&parent)?;
            }
        }
        Ok(self.root.join(rel))
    }

    fn remove(&self, rel: &Path, record: &Record) -> Result<()> {
        ensure!(!self.check, "stale generated output");
        let dest = self.target(rel)?;
        if digest(&dest)?.is_some() {
            ensure!(
                record.holds(&dest)? && record.added(&dest)?.is_empty(),
                "preserving modified file"
            );
            if dest.is_symlink() || dest.is_file() {
                fs::remove_file(dest)?;
            } else {
                fs::remove_dir_all(dest)?;
            }
        }
        Ok(())
    }

    pub fn copy_text(&mut self, rel: &Path, text: Result<String>) {
        // Most pre-tool calls find the same source. Avoid staging and swapping an identical rule.
        if let (Ok(body), Some(old)) = (&text, self.previous.get(rel)) {
            let dst = self.root.join(rel);
            if dst.canonicalize().ok().as_ref() == Some(&dst)
                && dst.is_file()
                && fs::read_to_string(&dst).as_ref().ok() == Some(body)
                && old.holds(&dst).unwrap_or_default()
            {
                self.current.insert(rel.to_owned(), old.clone());
                self.previous.remove(rel);
                return;
            }
        }
        self.generate(rel, |dst| Ok(fs::write(dst, text?)?));
    }

    pub fn generate(&mut self, rel: impl AsRef<Path>, write: impl FnOnce(&Path) -> Result<()>) {
        let rel = rel.as_ref();
        let old = self.previous.remove(rel);
        let result = (|| -> Result<Record> {
            let dst = self.target(rel)?;
            let actual = digest(&dst)?;
            let stage = if self.check {
                tempfile::tempdir()?
            } else {
                tempfile::Builder::new()
                    .prefix(".ccm-")
                    .tempdir_in(dst.parent().context("missing parent")?)?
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
            if (intact && dropped) || !new.holds(&dst)? {
                ensure!(
                    actual.is_none() || intact,
                    "preserving an unmanaged or modified file"
                );
                ensure!(!self.check, "missing or stale generated output");
                // Files somebody added to the folder stay, and its own are still kept current.
                let added = match &old {
                    Some(old) if intact => old.added(&dst)?,
                    _ => vec![],
                };
                for rel in &added {
                    let to = src.join(rel);
                    ensure!(
                        to.symlink_metadata().is_err(),
                        "preserving {}, which the harness now has too",
                        rel.display()
                    );
                    fs::create_dir_all(to.parent().context("missing parent")?)?;
                    copy_tree(&dst.join(rel), &to)?;
                }
                self.pending.insert(rel.to_owned(), new.clone());
                json_file::save(&self.sidecar, &self.pending)?;
                ensure!(digest(&dst)? == actual, "file changed during sync");
                publish(&src, &dst, actual.is_some())?;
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

    fn interrupt(root: &Path, state: &Path, name: &str) {
        let stopped = std::panic::catch_unwind(|| {
            Outputs::apply(root, state, false, |out| {
                out.copy_text(Path::new(name), Ok("interrupted".into()));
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
                out.copy_text(Path::new("rule"), Ok(body.into()));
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
        assert!(!Outputs::interrupted(&state));
    }

    #[test]
    fn pending_hash_does_not_disown_an_unpublished_target_or_claim_a_user_edit() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let state = root.join("delivery.json");
        let rule = root.join("rule");
        let write = |body: &str| {
            Outputs::apply(&root, &state, false, |out| {
                out.copy_text(Path::new("rule"), Ok(body.into()));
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
    fn session_start_finishes_delivery_even_after_a_repo_rules_refresh() {
        use crate::registry::{testkit, RegistryStore};
        let tmp = tempfile::tempdir().unwrap();
        let store = RegistryStore::new(tmp.path().join("config"));
        let space = testkit::space(&store, "dev", &tmp.path().join("dev")).unwrap();
        let source = space.kind_dir("sample").join("rules.md");
        fs::write(&source, "first").unwrap();
        let (id, w) = store.create("dev", "demo", &[]).unwrap();
        let state = store.state(id);
        let name = ".claude/rules/sample.md";
        interrupt(&w.path, &state, name);
        fs::write(&source, "latest").unwrap();
        fs::create_dir(w.path.join("worktrees")).unwrap();
        store.refresh_repo_rules(id, &w).unwrap();
        assert!(Outputs::interrupted(&state));
        assert!(store
            .session_context(&w.path)
            .unwrap()
            .unwrap()
            .contains("latest"));
        assert_eq!(fs::read_to_string(w.path.join(name)).unwrap(), "latest");
        assert!(!Outputs::interrupted(&state));
    }
}
