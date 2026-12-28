use super::{resolve::proximity, Registry, Workspace};
use anyhow::{bail, Result};
use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;

pub(super) fn folder_key(path: &Path) -> PathBuf {
    path.as_os_str().to_ascii_lowercase().into()
}

pub struct SessionIndex<'a> {
    paths: HashMap<PathBuf, Uuid>,
    pub work: HashMap<Uuid, Work<'a>>,
}

pub struct Work<'a> {
    pub workspace: &'a Workspace,
    /// The repos open in it or landed from it, by name.
    pub repos: Vec<&'a str>,
    pub linked_repo: Option<&'a str>,
    pub name: String,
    pub label: String,
}

impl<'a> SessionIndex<'a> {
    /// Follow links between workspaces, retaining the recorded path for a session whose folder moved.
    pub fn session_owner(&self, folder: &Path) -> Option<Uuid> {
        folder
            .canonicalize()
            .ok()
            .and_then(|path| self.owner(&path))
            .or_else(|| self.owner(folder))
    }

    pub fn owner(&self, folder: &Path) -> Option<Uuid> {
        folder_key(folder)
            .ancestors()
            .find_map(|p| self.paths.get(p).copied())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkFilter {
    pub repo: Option<String>,
    pub workspace: Option<String>,
    pub kind: Option<String>,
    pub space: Option<String>,
}

pub struct Selection {
    pub workspaces: HashSet<Uuid>,
    outside: Option<HashSet<String>>,
}

fn folder_names(path: &Path) -> impl Iterator<Item = &str> {
    path.components().filter_map(|part| match part {
        Component::Normal(name) => name.to_str(),
        _ => None,
    })
}

impl Selection {
    pub fn outside(&self, path: Option<&Path>) -> bool {
        self.outside.as_ref().is_some_and(|names| {
            names.is_empty()
                || path.is_some_and(|p| {
                    folder_names(p).any(|name| names.contains(&name.to_lowercase()))
                })
        })
    }
}

fn unknown(what: &str, key: &str, mut options: Vec<&str>) -> anyhow::Error {
    let needle = key.to_lowercase();
    options.sort_unstable();
    options.dedup();
    options.sort_by_cached_key(|s| proximity(&needle, s, &[]));
    options.truncate(5);
    anyhow::anyhow!(
        "unknown {what} {key:?}. Closest matches: {}",
        options.join(", ")
    )
}

impl Registry {
    /// Where work in the missing folder `cwd` goes on: the same subfolder of the workspace that moved from there, else
    /// that workspace's own folder.
    pub fn moved_to(&self, cwd: &Path) -> Result<Option<PathBuf>> {
        let key = folder_key(cwd);
        let former = self.workspaces.iter().flat_map(|(id, w)| {
            w.former_paths
                .iter()
                .map(move |p| (id, w, p.components().count(), folder_key(p)))
        });
        let Some((id, w, depth, _)) = former
            .filter(|(.., p)| key.starts_with(p))
            .max_by_key(|(_, _, depth, _)| *depth)
        else {
            return Ok(None);
        };
        anyhow::ensure!(
            w.archived_at.is_none(),
            "its workspace is archived. Run ccm workspace unarchive {id} first"
        );
        let rest: PathBuf = cwd.components().skip(depth).collect();
        let same = w.path.join(rest);
        Ok(Some(if same.is_dir() { same } else { w.path.clone() }))
    }

    pub fn session_index(&self) -> SessionIndex<'_> {
        let mut paths = HashMap::new();
        let mut work = HashMap::new();
        for (&id, w) in &self.workspaces {
            for p in std::iter::once(&w.path).chain(&w.former_paths) {
                paths.insert(folder_key(p), id);
            }
            let space = &self.spaces[&w.space];
            let open = w.repos.iter().map(|l| l.repo);
            let mut ids = open
                .chain(w.landed_repos.iter().copied())
                .collect::<Vec<_>>();
            ids.sort_unstable();
            ids.dedup();
            let mut repos = ids
                .iter()
                .map(|id| self.repos[id].name.as_str())
                .collect::<Vec<_>>();
            repos.sort_unstable();
            let name = if w.name.is_empty() {
                format!("New {}", w.kind)
            } else {
                w.name.clone()
            };
            let linked_repo = w.linked_repo.map(|id| self.repos[&id].name.as_str());
            let by_repo = space.kind(&w.kind).is_ok_and(|k| k.settings.by_repo);
            let label = match linked_repo.filter(|_| by_repo) {
                Some(repo) => format!("{repo} · {name}"),
                None => name.clone(),
            };
            work.insert(
                id,
                Work {
                    workspace: w,
                    repos,
                    linked_repo,
                    name,
                    label,
                },
            );
        }
        SessionIndex { paths, work }
    }

    pub fn select_work<'a>(
        &'a self,
        filter: &WorkFilter,
        cwd: &Path,
        folders: impl Iterator<Item = &'a Path>,
    ) -> Result<Selection> {
        let space = filter.space.as_deref();
        let in_space = |s: &str| space.is_none_or(|key| key == s);
        if let Some(key) = space {
            if !self.spaces.contains_key(key) {
                return Err(unknown(
                    "space",
                    key,
                    self.spaces.keys().map(String::as_str).collect(),
                ));
            }
        }
        let target = filter
            .workspace
            .as_deref()
            .map(|q| self.resolve_in(cwd, q, space))
            .transpose()?;
        if let Some(key) = filter.kind.as_deref() {
            let mut keys = Vec::new();
            for (s, cfg) in &self.spaces {
                if in_space(s) {
                    keys.extend(cfg.kinds.iter().map(|k| k.key.as_str()));
                }
            }
            keys.extend(
                self.workspaces
                    .values()
                    .filter(|w| in_space(&w.space))
                    .map(|w| w.kind.as_str()),
            );
            if !keys.contains(&key) {
                return Err(unknown("kind", key, keys));
            }
        }
        let mut outside =
            (space.is_none() && target.is_none() && filter.kind.is_none()).then(HashSet::new);
        let mut repos = HashSet::new();
        if let Some(key) = filter.repo.as_deref() {
            if key.trim().is_empty() {
                bail!("empty repo reference");
            }
            let query = key.to_lowercase();
            let mut candidates = vec![];
            let id = Uuid::parse_str(key)
                .ok()
                .filter(|id| self.repos.contains_key(id));
            let path = cwd.join(key).canonicalize().ok();
            let path_id = path.as_ref().and_then(|p| {
                self.repos
                    .iter()
                    .find(|(id, r)| p.starts_with(self.spaces[&r.space].repo_path(**id)))
                    .map(|(id, _)| *id)
            });
            for (&rid, r) in self.repos.iter().filter(|(_, r)| in_space(&r.space)) {
                let names = std::iter::once(&r.name).chain(&r.aliases);
                candidates.extend(names.clone().map(String::as_str));
                if id.or(path_id).map_or_else(
                    || names.clone().any(|n| n.to_lowercase() == query),
                    |id| id == rid,
                ) {
                    repos.insert(rid);
                    if let Some(set) = &mut outside {
                        set.extend(names.map(|n| n.to_lowercase()));
                    }
                }
            }
            if repos.is_empty() {
                let mut found = false;
                if let Some(set) = &mut outside {
                    set.insert(query.clone());
                    for name in folders.flat_map(folder_names) {
                        if name.to_lowercase() == query {
                            found = true;
                            break;
                        }
                        candidates.push(name);
                    }
                }
                if !found {
                    return Err(unknown("repo", key, candidates));
                }
            }
        }
        let workspaces = self
            .workspaces
            .iter()
            .filter(|(id, w)| {
                in_space(&w.space)
                    && target.is_none_or(|t| **id == t)
                    && filter.kind.as_ref().is_none_or(|k| k == &w.kind)
                    && (filter.repo.is_none() || w.in_any(&repos))
            })
            .map(|(&id, _)| id)
            .collect();
        Ok(Selection {
            workspaces,
            outside,
        })
    }
}
