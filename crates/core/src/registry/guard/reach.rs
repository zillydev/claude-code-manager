//! How much of the disk a word reaches: a path, what a glob matches, or everything `find` comes to.
use super::{
    links::canonical,
    words::{alternatives, from_home, resolve},
};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Reach {
    pub path: PathBuf,
    /// Only the entries of `path` this glob matches, instead of `path` itself.
    pub glob: Option<String>,
    /// Folders go with everything in them. Without this only files do.
    pub folders: bool,
    /// Links below lead on to what they name.
    pub links: bool,
}

/// A folder `find` starts from, as typed and as it resolves.
#[derive(Clone, PartialEq)]
pub(super) struct Root {
    typed: String,
    pub reach: Reach,
}

impl Root {
    /// Everything there is.
    pub fn disk() -> Self {
        Self {
            typed: "/".into(),
            reach: Reach {
                path: "/".into(),
                glob: None,
                folders: true,
                links: false,
            },
        }
    }
}

/// The folders each `find` read so far starts from. A mark in a word stands for a path one of them comes to.
#[derive(Default)]
pub(super) struct Found(Vec<Vec<Root>>);

/// Noncharacters around a mark's number, which no real path holds.
pub(super) const OPEN: char = '\u{fdd0}';
const CLOSE: char = '\u{fdd1}';

pub(super) fn marked(word: &str) -> bool {
    word.contains(OPEN)
}

/// What a word without braces or marks names.
fn plain(cwd: Option<&Path>, word: &str, home: &Path) -> Option<Reach> {
    let trimmed = word.trim_end_matches('/');
    let (dir, name) = trimmed.rsplit_once('/').unwrap_or((".", trimmed));
    let glob = name.contains(['*', '?', '[']);
    let target = match (glob, dir) {
        (true, "") => "/",
        (true, dir) => dir,
        _ => word,
    };
    Some(Reach {
        path: resolve(cwd, target, home)?,
        glob: glob.then(|| name.to_owned()),
        folders: false,
        links: false,
    })
}

/// How many folders the rest of a path climbs above a match, and where it goes from there.
fn climb(after: &str) -> (usize, PathBuf) {
    let (mut climbs, mut tail) = (0, PathBuf::new());
    // Text right after the mark is still part of the match's own name.
    let (_, rest) = after.split_once('/').unwrap_or_default();
    for part in Path::new(rest).components() {
        match part {
            Component::ParentDir if !tail.pop() => climbs += 1,
            Component::Normal(name) => tail.push(name),
            _ => (),
        }
    }
    (climbs, tail)
}

/// The folders up to `climbs` levels above the first match below `start`. Deeper matches climb to folders below it.
fn above(start: &Reach, climbs: usize) -> Vec<PathBuf> {
    if climbs == 0 {
        return Vec::new();
    }
    // What a glob matches lies one level below the folder.
    let own = usize::from(start.glob.is_none());
    let path = canonical(&start.path);
    let folders = path.ancestors().skip(own).take(climbs);
    folders.map(Path::to_owned).collect()
}

impl Found {
    /// Returns the mark for what `roots` lead to.
    pub fn add(&mut self, roots: Vec<Root>) -> String {
        self.0.push(roots);
        format!("{OPEN}{}{CLOSE}", self.0.len() - 1)
    }

    /// What comes before the first mark, the folders the mark stands for, and what comes after it.
    fn split<'a>(&self, path: &'a str) -> Option<(&'a str, &[Root], &'a str)> {
        let (before, rest) = path.split_once(OPEN)?;
        let (at, after) = rest.split_once(CLOSE)?;
        Some((before, self.0.get(at.parse::<usize>().ok()?)?, after))
    }

    /// Everything a word names. What a mark stands for takes its folders along, and `..` after it names more above.
    pub fn roots(&self, cwd: Option<&Path>, word: &str, home: &Path) -> Vec<Root> {
        let mut all = Vec::new();
        for word in alternatives(word) {
            let Some(reach) = plain(cwd, &word, home) else {
                continue;
            };
            let path = reach.path.to_string_lossy();
            match self.split(&path) {
                None => {
                    let typed = from_home(&word, home).map(|p| p.display().to_string());
                    let typed = typed.unwrap_or(word);
                    all.push(Root { typed, reach });
                }
                Some((before, roots, after)) => {
                    let (climbs, tail) = climb(after);
                    for root in roots {
                        let mut root = root.clone();
                        if !before.is_empty() {
                            root.typed = format!("{before}{}", root.typed);
                            let Some(named) = plain(None, &root.typed, home) else {
                                continue;
                            };
                            root.reach.path = named.path;
                            root.reach.glob = named.glob;
                        }
                        let above = above(&root.reach, climbs).into_iter().map(|dir| {
                            let path = dir.join(&tail);
                            Root {
                                typed: path.display().to_string(),
                                reach: Reach {
                                    path,
                                    ..reach.clone()
                                },
                            }
                        });
                        let above: Vec<_> = above.collect();
                        all.push(root);
                        all.extend(above);
                    }
                }
            }
        }
        all
    }
}
