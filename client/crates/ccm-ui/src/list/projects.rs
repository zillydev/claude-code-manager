//! The project selector, as Tauri's `projectGroups`, `matchProjectGroups`, `menuGroups` and `pinSelected` build it:
//! projects by name, split into their folders under the name only where folders share it; the selected one pinned on
//! top; type-to-filter by name, or by folder once the query holds `/`; and the one folder a pick names, which the Open
//! in Zed button and a new session use.

use std::collections::{BTreeMap, BTreeSet};

use ccm_domain::SessionRow;

use super::paths::{abbreviate, expand};

/// What the project filter names: every folder of a project name, or one folder.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProjectPick {
    Name(String),
    Dir(String),
}

impl ProjectPick {
    /// Settings' `ui.defaultProject`: `name:<label>` or `dir:<folder>` (a leading `~` expanded); anything else is none.
    pub fn parse(setting: &str, home: Option<&str>) -> Option<ProjectPick> {
        let (kind, value) = setting.split_once(':')?;
        let value = value.trim();
        if value.is_empty() {
            return None;
        }
        match kind {
            "name" => Some(ProjectPick::Name(value.to_owned())),
            "dir" => Some(ProjectPick::Dir(expand(value, home))),
            _ => None,
        }
    }

    /// The `ui.defaultProject` value `parse` reads back.
    pub fn setting(&self) -> String {
        match self {
            ProjectPick::Name(name) => format!("name:{name}"),
            ProjectPick::Dir(dir) => format!("dir:{dir}"),
        }
    }

    pub fn admits(&self, row: &SessionRow) -> bool {
        match self {
            ProjectPick::Name(name) => row.project == *name,
            ProjectPick::Dir(dir) => row.cwd.as_deref() == Some(dir.as_str()),
        }
    }

    /// The one folder this pick names among `rows`, if exactly one.
    pub fn folder(&self, rows: &[SessionRow]) -> Option<String> {
        if let ProjectPick::Dir(dir) = self {
            return Some(dir.clone());
        }
        let mut folders = rows.iter().filter(|r| self.admits(r)).filter_map(|r| r.cwd.as_deref());
        let first = folders.next()?;
        folders.all(|f| f == first).then(|| first.to_owned())
    }
}

/// A project name and every folder its sessions ran in, sorted; more than one is a collision the menu splits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectGroup {
    pub name: String,
    pub cwds: Vec<String>,
}

/// Every project among `rows` by name, case-insensitively (Tauri's `localeCompare`, near enough), a row without a
/// folder adding none.
pub fn groups(rows: &[SessionRow]) -> Vec<ProjectGroup> {
    let mut by: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for r in rows {
        let cwds = by.entry(r.project.as_str()).or_default();
        if let Some(cwd) = r.cwd.as_deref().filter(|c| !c.is_empty()) {
            cwds.insert(cwd);
        }
    }
    let mut out: Vec<ProjectGroup> = by
        .into_iter()
        .map(|(name, cwds)| ProjectGroup { name: name.to_owned(), cwds: cwds.into_iter().map(Into::into).collect() })
        .collect();
    sort(&mut out);
    out
}

fn sort(groups: &mut [ProjectGroup]) {
    groups.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.name.cmp(&b.name)));
}

/// The groups `query` keeps: a plain word matches names only, with every folder, so `lab` skips projects under
/// `…/lab/…`; a query holding `/` searches folders instead, narrowing each group to the ones that hold it.
pub fn matching(groups: &[ProjectGroup], query: &str) -> Vec<ProjectGroup> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return groups.to_vec();
    }
    if !query.contains('/') {
        return groups.iter().filter(|g| g.name.to_lowercase().contains(&query)).cloned().collect();
    }
    let narrowed = groups.iter().map(|g| ProjectGroup {
        name: g.name.clone(),
        cwds: g.cwds.iter().filter(|c| c.to_lowercase().contains(&query)).cloned().collect(),
    });
    narrowed.filter(|g| !g.cwds.is_empty()).collect()
}

/// `narrowed` (the provider filter's projects) with the `selected` one merged back from `all`, so narrowing never
/// strands a pick outside its own menu.
pub fn offered(all: &[ProjectGroup], mut narrowed: Vec<ProjectGroup>, selected: Option<&ProjectPick>) -> Vec<ProjectGroup> {
    let Some(pick) = selected else { return narrowed };
    let holds = |g: &ProjectGroup| match pick {
        ProjectPick::Name(name) => g.name == *name,
        ProjectPick::Dir(dir) => g.cwds.contains(dir),
    };
    if narrowed.iter().any(holds) {
        return narrowed;
    }
    let Some(from) = all.iter().find(|g| holds(g)) else { return narrowed };
    let kept = match pick {
        ProjectPick::Name(_) => from.cwds.clone(),
        ProjectPick::Dir(dir) => vec![dir.clone()],
    };
    match narrowed.iter_mut().find(|g| g.name == from.name) {
        Some(g) => {
            g.cwds.extend(kept);
            g.cwds.sort();
            g.cwds.dedup();
        }
        None => narrowed.push(ProjectGroup { name: from.name.clone(), cwds: kept }),
    }
    sort(&mut narrowed);
    narrowed
}

/// One row of the selector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectChoice {
    /// `None` for the row that lists every project.
    pub pick: Option<ProjectPick>,
    pub label: String,
    /// The whole folder, the row's tooltip.
    pub folder: Option<String>,
    /// The name a split project's folder rows sit under.
    pub section: Option<String>,
    /// A rule above: the pinned pick's line under it.
    pub divider: bool,
}

/// The selector's rows for `query`: `none` while nothing is typed, then each project by its name, or by its folders
/// under its name where folders share it; the `selected` row pinned on top. A shared name stays split when a path
/// query keeps one of its folders, so `work/mono` picks that one folder.
pub fn choices(groups: &[ProjectGroup], selected: Option<&ProjectPick>, query: &str, none: &str, home: Option<&str>) -> Vec<ProjectChoice> {
    let row = |pick, label, folder, section| ProjectChoice { pick, label, folder, section, divider: false };
    let shared: BTreeSet<&str> = groups.iter().filter(|g| g.cwds.len() > 1).map(|g| g.name.as_str()).collect();
    let mut rows = Vec::new();
    if query.trim().is_empty() {
        rows.push(row(None, none.to_owned(), None, None));
    }
    for g in matching(groups, query) {
        if shared.contains(g.name.as_str()) {
            let dir = |c: &String| row(Some(ProjectPick::Dir(c.clone())), abbreviate(c, home), Some(c.clone()), Some(g.name.clone()));
            rows.extend(g.cwds.iter().map(dir));
        } else {
            rows.push(row(Some(ProjectPick::Name(g.name.clone())), g.name.clone(), g.cwds.first().cloned(), None));
        }
    }
    pin(rows, selected)
}

/// The `selected` row moved to the top without its section (the rows it leaves keep the header), a rule under it.
fn pin(mut rows: Vec<ProjectChoice>, selected: Option<&ProjectPick>) -> Vec<ProjectChoice> {
    let Some(at) = rows.iter().position(|r| r.pick.as_ref() == selected).filter(|at| *at > 0) else { return rows };
    let picked = ProjectChoice { section: None, ..rows.remove(at) };
    rows[0].divider = true;
    rows.insert(0, picked);
    rows
}

/// What the selector's button says for `pick`: its name, and a split project's name beside the folder.
pub fn pick_label(pick: &ProjectPick, groups: &[ProjectGroup], home: Option<&str>) -> String {
    match pick {
        ProjectPick::Name(name) => name.clone(),
        ProjectPick::Dir(dir) => match groups.iter().find(|g| g.cwds.contains(dir)) {
            Some(g) if g.cwds.len() > 1 => format!("{} · {}", g.name, abbreviate(dir, home)),
            _ => abbreviate(dir, home),
        },
    }
}
