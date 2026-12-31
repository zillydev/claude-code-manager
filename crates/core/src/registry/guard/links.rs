//! Where a path leads, and which links it passes on the way.
use super::words::matches;
use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path, PathBuf},
};

/// Where a path leads with every link followed. Its last parts need not exist.
pub(super) fn canonical(path: &Path) -> PathBuf {
    path.canonicalize()
        .unwrap_or_else(|_| settled(&follow(path).1))
}

/// The most links the kernel follows in one path.
const MAX_LINKS: usize = 40;

/// A link on the way to a path.
pub(super) struct Hop {
    /// Where the link lies.
    pub link: PathBuf,
    /// The way on from what it names.
    rest: PathBuf,
}

/// Each link on the way to what `path` names, and the end of the way, which need not exist.
pub(super) fn follow(path: &Path) -> (Vec<Hop>, PathBuf) {
    // Without a root, `..` and the folder of a first link would be lost.
    let path = &std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let steps = |path: &Path| {
        let parts = path.components().rev().map(|c| c.as_os_str().to_owned());
        parts.collect::<Vec<_>>()
    };
    let mut links = Vec::new();
    let mut at = PathBuf::new();
    let mut left = steps(path);
    while let Some(step) = left.pop() {
        match Path::new(&step).components().next() {
            Some(Component::ParentDir) => {
                at.pop();
            }
            Some(Component::CurDir) | None => (),
            Some(_) => {
                at.push(&step);
                if links.len() < MAX_LINKS {
                    if let Ok(target) = at.read_link() {
                        links.push(Hop {
                            link: placed(&at),
                            rest: left.iter().rev().collect(),
                        });
                        // An absolute target replaces the rest when its root is pushed.
                        at.pop();
                        left.extend(steps(&target));
                    }
                }
            }
        }
    }
    (links, at)
}

/// Every name `path` is lost with: its end, and `path` as it goes on from each link on the way.
pub(super) fn names(path: &Path) -> Vec<PathBuf> {
    let (hops, _) = follow(path);
    let through = hops.iter().map(|hop| hop.link.join(&hop.rest));
    through.chain([canonical(path)]).collect()
}

/// A path without its `.` and `..`, as a shell reads one: `..` takes back the name before it, link or not.
pub(super) fn lexical(path: &Path) -> PathBuf {
    let mut at = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => drop(at.pop()),
            Component::CurDir => (),
            _ => at.push(part),
        }
    }
    at
}

/// A path without links, with the part that exists spelled as the disk has it.
fn settled(path: &Path) -> PathBuf {
    let known = path.ancestors().find_map(|dir| {
        let rest = path.strip_prefix(dir).ok()?;
        Some(dir.canonicalize().ok()?.join(rest))
    });
    known.unwrap_or_else(|| path.to_owned())
}

/// A path with links resolved except in its last component.
pub(super) fn placed(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => canonical(parent).join(name),
        _ => canonical(path),
    }
}

pub(super) enum Walk<T> {
    Clear,
    Found(T),
    /// The limit came before the end.
    TooLong,
}

/// Asks `check` about each link below `dir` and where it leads, then goes on into the folders links lead to. With a
/// `glob`, only the entries of `dir` it matches count. Links that stay below `dir` need no check of their own. Reads at
/// most `limit` entries.
pub(super) fn linked<T>(
    dir: &Path,
    glob: Option<&str>,
    limit: usize,
    check: impl Fn(&Path, &Path) -> Option<T>,
) -> Walk<T> {
    let (top, all) = (canonical(dir), glob.is_none());
    let mut seen = BTreeSet::new();
    let mut left = vec![(top.clone(), glob)];
    let mut read = 0;
    while let Some((dir, glob)) = left.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            read += 1;
            if read > limit {
                return Walk::TooLong;
            }
            if glob.is_some_and(|glob| !matches(glob, &entry.file_name().to_string_lossy())) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                left.push((path, None));
            } else if kind.is_symlink() {
                let target = canonical(&path);
                if all && target.starts_with(&top) || !seen.insert(target.clone()) {
                    continue;
                }
                if let Some(found) = check(&path, &target) {
                    return Walk::Found(found);
                }
                if target.is_dir() {
                    left.push((target, None));
                }
            }
        }
    }
    Walk::Clear
}
