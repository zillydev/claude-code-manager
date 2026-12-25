//! Removes checkouts in steps a killed command can leave at any point. A checkout moves to `checkout` in a slot of its
//! own, git's record of it follows as `record`, and once nothing new is found the folder becomes `trash`.
use super::{
    copies::{env_files, saved},
    git::{command, git, quoted, text},
    space::directory,
};
use anyhow::{ensure, Context, Result};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::{fs, io::ErrorKind};
use uuid::Uuid;

const CHECKOUT: &str = "checkout";
const TRASH: &str = "trash";
const RECORD: &str = "record";
/// Names the folder a slot's checkout came from. Written first, so its time is when the removal began.
const ORIGIN: &str = "origin";

/// Files a removal could not delete, or kept because they are new.
pub(super) struct Leftover {
    pub origin: PathBuf,
    pub why: String,
}

/// Where removed checkouts wait to be deleted, each in its own slot.
pub(super) fn removing(main: &Path) -> PathBuf {
    main.with_added_extension("removing")
}

/// Removes a checkout whose work is saved. Answers why files are left when only deleting them failed.
pub(super) fn remove_checkout(main: &Path, path: &Path) -> Result<Option<String>> {
    let slot = open_slot(main, path)?;
    let moved = (|| {
        saved(path)?;
        let record = PathBuf::from(git(path, &["rev-parse", "--absolute-git-dir"])?);
        ensure!(
            !record.join("locked").try_exists()?,
            "locked checkout. Run git -C {} worktree unlock {}",
            quoted(main.display()),
            quoted(path.display())
        );
        take(path, &slot, CHECKOUT)
    })();
    if let Err(e) = moved {
        let _ = delete_slot(&slot);
        return Err(e);
    }
    detach(main, &slot)?;
    Ok(finish(&slot).err().map(|e| format!("{e:#}")))
}

/// Removes a private checkout of `ccm`'s own, whatever state it is in.
pub(super) fn discard_checkout(main: &Path, path: &Path) -> Result<()> {
    if path.try_exists()? {
        let slot = open_slot(main, path)?;
        if let Err(e) = take(path, &slot, TRASH) {
            let _ = delete_slot(&slot);
            return Err(e);
        }
        detach(main, &slot)?;
        finish(&slot)?;
    }
    // Git records a checkout before its folder points back, so a killed one can leave only the record.
    if let Some(record) = record_of(main, path) {
        delete(&record)?;
    }
    Ok(())
}

/// Git's record of the checkout at `path`, found without that folder's help.
fn record_of(main: &Path, path: &Path) -> Option<PathBuf> {
    let records = fs::read_dir(main.join(".git/worktrees")).ok()?.flatten();
    records.map(|entry| entry.path()).find(|record| {
        let back = fs::read_to_string(record.join("gitdir")).unwrap_or_default();
        lexical(&record.join(back.trim_end())) == path.join(".git")
    })
}

/// Finishes earlier removals. What is left never stands in the way of another checkout.
pub(super) fn finish_removals(main: &Path) -> Vec<Leftover> {
    let base = removing(main);
    let mut left = Vec::new();
    for entry in fs::read_dir(&base).into_iter().flatten().flatten() {
        let slot = entry.path();
        if entry.file_name() == ".DS_Store" {
            let _ = fs::remove_file(slot);
        } else if Uuid::parse_str(&entry.file_name().to_string_lossy()).is_ok() {
            if let Err(e) = detach(main, &slot).and_then(|()| finish(&slot)) {
                left.push(Leftover {
                    origin: origin(&slot).unwrap_or_default(),
                    why: format!("{e:#}"),
                });
            }
        }
    }
    let _ = fs::remove_dir(base);
    left
}

fn open_slot(main: &Path, path: &Path) -> Result<PathBuf> {
    let base = removing(main);
    directory(&base)?;
    let slot = base.join(Uuid::now_v7().to_string());
    fs::create_dir(&slot)?;
    fs::write(slot.join(ORIGIN), text(path)?)?;
    Ok(slot)
}

fn origin(slot: &Path) -> Result<PathBuf> {
    Ok(fs::read_to_string(slot.join(ORIGIN))?.into())
}

fn take(path: &Path, slot: &Path, name: &str) -> Result<()> {
    fs::rename(path, slot.join(name)).with_context(|| format!("moving {}", path.display()))
}

fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            out.pop();
        } else {
            out.push(part);
        }
    }
    out
}

/// Moves git's record of a moved checkout beside it, which frees its branch and its name.
fn detach(main: &Path, slot: &Path) -> Result<()> {
    let record = slot.join(RECORD);
    if record.try_exists()? {
        return Ok(());
    }
    let mut pointer = None;
    for name in [CHECKOUT, TRASH] {
        match fs::read_to_string(slot.join(name).join(".git")) {
            Ok(text) => pointer = Some(text),
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    let Some(pointer) = pointer else {
        return Ok(());
    };
    let name = Path::new(pointer.trim_end())
        .file_name()
        .context("invalid .git file")?;
    let admin = main.join(".git/worktrees").join(name);
    let Ok(back) = fs::read_to_string(admin.join("gitdir")) else {
        return Ok(());
    };
    // Once the record is pruned, a later checkout can have the same name.
    let origin = origin(slot)?.join(".git");
    if lexical(&admin.join(back.trim_end())) != origin || origin.try_exists()? {
        return Ok(());
    }
    // The relative path in this file stops resolving once the record moves, and HEAD once its branch is deleted.
    fs::write(admin.join("commondir"), text(&main.join(".git"))?)?;
    if let Ok(tip) = git(
        main,
        &[&format!("--git-dir={}", text(&admin)?), "rev-parse", "HEAD"],
    ) {
        fs::write(admin.join("HEAD"), format!("{tip}\n"))?;
    }
    fs::rename(admin, record)?;
    Ok(())
}

fn finish(slot: &Path) -> Result<()> {
    let checkout = slot.join(CHECKOUT);
    if checkout.try_exists()? {
        ensure!(
            slot.join(RECORD).try_exists()?,
            "git's record of {} is gone, so changes in it cannot be found. Save any files you need and delete {}",
            checkout.display(),
            slot.display()
        );
        let new = added(slot)
            .with_context(|| format!("checking {} before deleting it", checkout.display()))?;
        ensure!(
            new.is_empty(),
            "kept {}, where files changed while it was being removed. Save them and delete that folder:\n{}",
            slot.display(),
            new.join("\n")
        );
        fs::rename(checkout, slot.join(TRASH))?;
    }
    delete_slot(slot).with_context(|| format!("could not delete {}, which can go", slot.display()))
}

/// Work that reached a checkout after it was found to be saved.
fn added(slot: &Path) -> Result<Vec<String>> {
    let checkout = slot.join(CHECKOUT);
    let record = format!("--git-dir={}", text(&slot.join(RECORD))?);
    let tree = format!("--work-tree={}", text(&checkout)?);
    let at = [record.as_str(), tree.as_str()];
    let run = |args: &[&str]| -> Result<Vec<String>> {
        let out = command(&checkout, &[&at, args].concat())?;
        ensure!(
            out.status.success(),
            "git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(out
            .stdout
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect())
    };
    let mut new = run(&[
        "status",
        "--ignore-submodules=all",
        "--porcelain",
        "--untracked-files=all",
        "-z",
    ])?;
    new.extend(env_files(&checkout, &at)?);
    // A moved submodule no longer finds its repository, so only file times tell.
    let began = slot.join(ORIGIN).metadata()?;
    let began = (began.mtime(), began.mtime_nsec());
    for entry in run(&["ls-files", "--stage", "-z"])? {
        if let Some((_, module)) = entry
            .strip_prefix("160000 ")
            .and_then(|s| s.split_once('\t'))
        {
            newer(&checkout.join(module), began, &mut new)?;
        }
    }
    Ok(new)
}

fn newer(dir: &Path, began: (i64, i64), found: &mut Vec<String>) -> Result<()> {
    if !dir.is_dir() || dir.is_symlink() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if meta.is_dir() {
            newer(&entry.path(), began, found)?;
        } else if (meta.ctime(), meta.ctime_nsec()) > began {
            found.push(entry.path().display().to_string());
        }
    }
    Ok(())
}

fn delete_slot(slot: &Path) -> Result<()> {
    // The origin goes last, since a retry needs it.
    for name in [TRASH, RECORD] {
        let path = slot.join(name);
        if path.try_exists()? {
            delete(&path)?;
        }
    }
    for name in [".DS_Store", ORIGIN] {
        let _ = fs::remove_file(slot.join(name));
    }
    fs::remove_dir(slot)?;
    if let Some(base) = slot.parent() {
        let _ = fs::remove_dir(base);
    }
    Ok(())
}

fn delete(path: &Path) -> Result<()> {
    fn unlock(dir: &Path) -> std::io::Result<()> {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                unlock(&entry.path())?;
            }
        }
        Ok(())
    }
    // Package caches such as Go's are read-only folders.
    fs::remove_dir_all(path).or_else(|_| unlock(path).and_then(|()| fs::remove_dir_all(path)))?;
    Ok(())
}
