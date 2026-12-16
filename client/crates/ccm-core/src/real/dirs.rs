use ccm_domain::{DirEntry, DirListing};
use std::{collections::BTreeSet, io, path::Path};

const LIMIT: usize = 512;

pub(super) fn list(path: &str, home: Option<&Path>) -> io::Result<DirListing> {
    let dir = if path == "~" || path.starts_with("~/") {
        home.ok_or_else(|| io::Error::other("home directory unavailable"))?.join(path[1..].trim_start_matches('/'))
    } else {
        Path::new(path).to_owned()
    };
    if !dir.is_absolute() {
        return Err(io::Error::other("expected an absolute path or ~/"));
    }
    let mut names = BTreeSet::new();
    let mut truncated = false;
    for item in std::fs::read_dir(&dir)? {
        let item = item?;
        if item.path().is_dir()
            && let Ok(name) = item.file_name().into_string()
        {
            names.insert(name);
            if names.len() > LIMIT {
                names.pop_last();
                truncated = true;
            }
        }
    }
    let entries = names
        .into_iter()
        .map(|name| {
            let child = dir.join(&name);
            let is_git = child.join(".git").exists();
            let branch = is_git.then(|| crate::store::branch_of(&child)).flatten();
            DirEntry { name, is_git, branch }
        })
        .collect();
    Ok(DirListing { path: dir.display().to_string(), entries, truncated })
}
