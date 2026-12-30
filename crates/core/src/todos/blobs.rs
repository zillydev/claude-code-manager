use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};

use super::model::{lower_hex, Data, FileRef};
use crate::store::json_file;

fn extension(s: &str) -> bool {
    (1..=16).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

pub(super) fn valid_name(name: &str) -> bool {
    match name.split_once('.') {
        Some((hash, ext)) => lower_hex(hash, 64) && extension(ext),
        None => lower_hex(name, 64),
    }
}

pub(super) struct Blobs {
    pub dir: PathBuf,
    created: Vec<PathBuf>,
    pub removed: Vec<String>,
    pub sweep: bool,
}

impl Blobs {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            created: vec![],
            removed: vec![],
            sweep: false,
        }
    }

    fn check_dir(&self) -> Result<bool> {
        match fs::symlink_metadata(&self.dir) {
            Ok(m) => {
                ensure!(m.is_dir(), "{} must be a directory", self.dir.display());
                Ok(true)
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    pub fn attach(&mut self, names: &mut Vec<FileRef>, files: &[PathBuf]) -> Result<()> {
        for file in files {
            self.add(names, file)
                .with_context(|| format!("attaching {}", file.display()))?;
        }
        Ok(())
    }

    fn add(&mut self, names: &mut Vec<FileRef>, file: &Path) -> Result<()> {
        ensure!(fs::metadata(file)?.is_file(), "expected a regular file");
        let bytes = fs::read(file)?;
        let display = file
            .file_name()
            .context("missing filename")?
            .to_string_lossy();
        self.bytes(names, &display, &bytes)
    }

    pub fn bytes(&mut self, names: &mut Vec<FileRef>, display: &str, bytes: &[u8]) -> Result<()> {
        let file = Path::new(display);
        let mut name = format!("{:x}", Sha256::digest(bytes));
        if let Some(ext) = file
            .extension()
            .and_then(|s| s.to_str())
            .map(str::to_ascii_lowercase)
            .filter(|s| extension(s))
        {
            name.push('.');
            name.push_str(&ext);
        }
        if !self.check_dir()? {
            fs::create_dir(&self.dir)?;
        }
        let path = self.dir.join(&name);
        match fs::symlink_metadata(&path) {
            Ok(m) => ensure!(m.is_file(), "invalid attachment {}", path.display()),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                json_file::write_atomic(&path, bytes)?;
                self.created.push(path);
            }
            Err(e) => return Err(e.into()),
        }
        if !names.iter().any(|f| f.name == name) {
            names.push(FileRef {
                name,
                display_name: display.into(),
            });
        }
        Ok(())
    }

    pub fn detach(&mut self, names: &mut Vec<FileRef>, blob: &str) -> Result<()> {
        let path = Path::new(blob);
        let i = if path.is_absolute() {
            names
                .iter()
                .position(|n| self.dir.join(&n.name).as_os_str() == path.as_os_str())
                .context("expected a full managed attachment path")?
        } else if let Some(i) = names.iter().position(|n| n.name == blob) {
            i
        } else {
            ensure!(
                blob.len() >= 8,
                "attachment prefix needs at least 8 characters"
            );
            let mut matches = names
                .iter()
                .enumerate()
                .filter(|(_, n)| n.name.starts_with(blob));
            let (i, _) = matches.next().context("attachment not found")?;
            ensure!(matches.next().is_none(), "ambiguous attachment prefix");
            i
        };
        self.removed.push(names.remove(i).name);
        Ok(())
    }

    pub fn committed(&mut self, data: &Data) -> Result<Vec<String>> {
        self.created.clear();
        if (!self.sweep && self.removed.is_empty()) || !self.check_dir()? {
            return Ok(vec![]);
        }
        let keep: HashSet<_> = data
            .items
            .iter()
            .flat_map(|t| t.attachments.iter().map(|f| std::ffi::OsStr::new(&f.name)))
            .collect();
        let mut paths = Vec::new();
        if self.sweep {
            for entry in fs::read_dir(&self.dir)? {
                let entry = entry?;
                if !entry.file_type()?.is_dir() {
                    paths.push(entry.file_name());
                }
            }
            paths.sort();
        } else {
            paths.extend(self.removed.iter().map(Into::into));
        }
        let mut deleted = Vec::new();
        for name in paths {
            if keep.contains(name.as_os_str()) {
                continue;
            }
            match fs::remove_file(self.dir.join(&name)) {
                Ok(()) => deleted.push(name.to_string_lossy().into_owned()),
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => bail!("removing {name:?}: {e}"),
            }
        }
        Ok(deleted)
    }
}

impl Drop for Blobs {
    fn drop(&mut self) {
        for path in &self.created {
            let _ = fs::remove_file(path);
        }
    }
}
