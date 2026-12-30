//! Where a path leads, and which links it passes on the way.
use std::path::{Component, Path, PathBuf};

/// Where a path leads with every link followed. Its last parts need not exist.
pub(super) fn canonical(path: &Path) -> PathBuf {
    path.canonicalize()
        .unwrap_or_else(|_| settled(&follow(path).1))
}

/// The most links the kernel follows in one path.
const MAX_LINKS: usize = 40;

/// Each link on the way to what `path` names, where it lies, and the end of the way, which need not exist.
pub(super) fn follow(path: &Path) -> (Vec<PathBuf>, PathBuf) {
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
                        links.push(placed(&at));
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
