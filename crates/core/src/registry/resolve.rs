use super::{Registry, Workspace};
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;
use uuid::Uuid;

impl Workspace {
    pub fn matches(&self, text: &str) -> bool {
        let needle = text.to_lowercase();
        std::iter::once(&self.name)
            .chain(&self.aliases)
            .any(|s| s.to_lowercase().contains(&needle))
    }
}

impl Registry {
    pub fn space_at(&self, path: &Path) -> Option<&str> {
        self.spaces
            .iter()
            .filter(|(_, s)| path.starts_with(&s.root))
            .max_by_key(|(_, s)| s.root.components().count())
            .map(|(key, _)| key.as_str())
    }

    pub fn containing(&self, path: &Path) -> Option<(Uuid, &Workspace)> {
        self.workspaces
            .iter()
            .filter(|(_, w)| path.starts_with(&w.path))
            .max_by_key(|(_, w)| w.path.components().count())
            .map(|(id, w)| (*id, w))
    }

    pub fn resolve(&self, cwd: &Path, reference: Option<&str>) -> Result<Uuid> {
        let Some(query) = reference else {
            let path = cwd.canonicalize().context("resolving current directory")?;
            return self
                .containing(&path)
                .map(|(id, _)| id)
                .with_context(|| format!("no workspace contains {}", path.display()));
        };
        self.resolve_in(cwd, query, None)
    }

    pub(super) fn resolve_in(&self, cwd: &Path, query: &str, space: Option<&str>) -> Result<Uuid> {
        resolve(
            "workspace",
            query,
            cwd,
            self.workspaces
                .iter()
                .filter(|(_, w)| space.is_none_or(|s| s == w.space))
                .map(|(id, w)| Candidate {
                    id: *id,
                    space: &w.space,
                    name: &w.name,
                    aliases: &w.aliases,
                    path: w.path.clone(),
                    active: w.archived_at.is_none(),
                }),
        )
    }

    pub fn resolve_repo(&self, cwd: &Path, query: &str, space: Option<&str>) -> Result<Uuid> {
        resolve(
            "repo",
            query,
            cwd,
            self.repos
                .iter()
                .filter(|(_, r)| space.is_none_or(|s| s == r.space))
                .map(|(id, r)| Candidate {
                    id: *id,
                    space: &r.space,
                    name: &r.name,
                    aliases: &r.aliases,
                    path: self.spaces[&r.space].repo_path(*id),
                    active: r.archived_at.is_none(),
                }),
        )
    }
}

struct Candidate<'a> {
    id: Uuid,
    space: &'a str,
    name: &'a str,
    aliases: &'a [String],
    path: std::path::PathBuf,
    active: bool,
}

fn resolve<'a>(
    kind: &str,
    query: &str,
    cwd: &Path,
    items: impl Iterator<Item = Candidate<'a>>,
) -> Result<Uuid> {
    ensure!(!query.trim().is_empty(), "empty {kind} reference");
    let items: Vec<_> = items.collect();
    if let Ok(id) = Uuid::parse_str(query) {
        if items.iter().any(|c| c.id == id) {
            return Ok(id);
        }
    }
    if let Ok(path) = cwd.join(query).canonicalize() {
        if let Some(c) = items
            .iter()
            .filter(|c| path.starts_with(&c.path))
            .max_by_key(|c| c.path.components().count())
        {
            return Ok(c.id);
        }
    }
    let needle = query.to_lowercase();
    let exact = items
        .iter()
        .filter(|c| {
            c.name.to_lowercase() == needle || c.aliases.iter().any(|a| a.to_lowercase() == needle)
        })
        .collect::<Vec<_>>();
    let mut active = exact.iter().filter(|c| c.active);
    if let (Some(c), None) = (active.next(), active.next()) {
        return Ok(c.id);
    }
    let hits = if exact.is_empty() && kind == "workspace" {
        items
            .iter()
            .filter(|c| c.name.to_lowercase().contains(&needle))
            .collect()
    } else {
        exact
    };
    let rows = |hits: &[&Candidate<'_>]| {
        hits.iter()
            .map(|c| {
                format!(
                    "{} space={} name={:?} archived={} aliases={:?}",
                    c.id, c.space, c.name, !c.active, c.aliases
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    match hits.as_slice() {
        [one] => return Ok(one.id),
        [] => (),
        _ => bail!("ambiguous {kind} {query:?}:\n{}", rows(&hits)),
    }
    ensure!(!items.is_empty(), "{kind} {query:?} not found");
    let mut near = items.iter().collect::<Vec<_>>();
    near.sort_by_cached_key(|c| proximity(&needle, c.name, c.aliases));
    near.truncate(5);
    bail!(
        "{kind} {query:?} not found. Closest matches:\n{}",
        rows(&near)
    )
}

pub(super) fn proximity(needle: &str, name: &str, aliases: &[String]) -> (bool, usize) {
    let rank = |label: &str| {
        let label = label.to_lowercase();
        (!label.contains(needle), distance(&label, needle))
    };
    aliases
        .iter()
        .fold(rank(name), |best, alias| best.min(rank(alias)))
}

fn distance(a: &str, b: &str) -> usize {
    let mut row = (0..=b.len()).collect::<Vec<_>>();
    for (i, x) in a.bytes().enumerate() {
        let mut last = i;
        row[0] = i + 1;
        for (j, y) in b.bytes().enumerate() {
            let v = (row[j].min(row[j + 1]) + 1).min(last + usize::from(x != y));
            last = row[j + 1];
            row[j + 1] = v;
        }
    }
    row[b.len()]
}
