//! The main copies and `ccm` stores that no command may take along with a folder above them.
use super::{
    deny,
    links::{canonical, linked, names, placed, Walk},
    reach::Reach,
    words, Refusal,
};
use crate::{
    registry::{Registry, RegistryStore},
    store::paths,
};
use std::path::{Path, PathBuf};

/// The most entries read to see where links lead, well within the seconds a client gives the guard.
const MAX_ENTRIES: usize = 50_000;

pub(super) struct Protected {
    path: PathBuf,
    rule: &'static str,
    what: String,
}

impl RegistryStore {
    pub(super) fn protected_files(&self) -> [(PathBuf, &'static str); 4] {
        [
            (
                paths::registry_json(&self.dir),
                "ccm space, ccm workspace or ccm repo",
            ),
            (paths::todos_json(&self.dir), "ccm todo"),
            (self.dir.join("todos.v1.json"), "ccm todo migrate-v2"),
            (self.dir.join("todos.archive.json"), "ccm workspace archive"),
        ]
    }

    pub(super) fn protected(&self, reg: &Registry) -> Vec<Protected> {
        let mut all = Vec::new();
        let mut protect = |path: &Path, rule, what: String| {
            if path.exists() {
                all.extend(names(path).into_iter().map(|path| Protected {
                    path,
                    rule,
                    what: what.clone(),
                }));
            }
        };
        for (file, _) in self.protected_files() {
            let what = format!("{}, which only ccm changes", file.display());
            protect(&file, "store-edit", what);
        }
        let dir = self.dir.join("automations");
        let what = format!("{}, which only ccm automation changes", dir.display());
        protect(&dir, "store-edit", what);
        for (id, repo) in &reg.repos {
            let what = format!(
                "the main copy of {}, which changes only by merge",
                repo.name
            );
            let main = reg.spaces[&repo.space].repo_path(*id);
            protect(&main, "main-edit", what);
        }
        all
    }
}

/// The refusal for a command that would `act` on all of `reach`. `edit` refuses a single path.
pub(super) fn block(
    all: &[Protected],
    reach: &Reach,
    act: &str,
    edit: impl Fn(&Path) -> Option<Refusal>,
) -> Option<Refusal> {
    let direct = edit(&reach.path).or_else(|| parent_block(all, reach, act));
    if direct.is_some() || !reach.links {
        return direct;
    }
    let beyond = linked(
        &reach.path,
        reach.glob.as_deref(),
        MAX_ENTRIES,
        |link, target| {
            let target = Reach {
                path: target.to_owned(),
                glob: None,
                folders: true,
                links: false,
            };
            edit(link).or_else(|| parent_block(all, &target, act))
        },
    );
    match beyond {
        Walk::Clear => None,
        Walk::Found(refusal) => Some(refusal),
        Walk::TooLong => Some(deny(
            "link-reach",
            "This follows links through more files than the guard can check. Leave out -L or name a smaller folder.",
        )),
    }
}

fn parent_block(all: &[Protected], reach: &Reach, act: &str) -> Option<Refusal> {
    let (path, glob) = (reach.path.as_path(), reach.glob.as_deref());
    // Removing a link leaves its target, except when a trailing slash names the target.
    let link =
        glob.is_none() && path.is_symlink() && !path.as_os_str().as_encoded_bytes().ends_with(b"/");
    let path = if link { placed(path) } else { canonical(path) };
    let held = all.iter().find(|p| {
        p.path.strip_prefix(&path).is_ok_and(|rel| {
            let named = rel.iter().count() == usize::from(glob.is_some());
            let reached = reach.folders || link || named && !p.path.is_dir();
            reached
                && glob.is_none_or(|glob| {
                    rel.iter()
                        .next()
                        .is_some_and(|name| words::matches(glob, &name.to_string_lossy()))
                })
        })
    })?;
    Some(deny(
        held.rule,
        format!(
            "This would {act} {}. {} just the files you mean.",
            held.what,
            if act == "remove" { "Remove" } else { "Change" }
        ),
    ))
}
