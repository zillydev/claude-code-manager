//! The project selector:
//! projects by name across every machine, split into their folders under the name only where one machine holds two
//! folders of it; the selected one pinned on top; type-to-filter by name, or by folder once the query holds `/`; and
//! the one folder a pick names, which the Open in Zed button and a new session use.

use std::collections::{BTreeMap, BTreeSet};

use ccm_domain::SessionRow;
use ccm_domain::backend::projects::ProjectsDoc;
pub use ccm_domain::pick::{Folder, Places, ProjectPick};

use super::paths::abbreviate;
use super::registry::{BETWEEN, Project, capitalized};

/// A project name and every folder its sessions ran in, sorted, This Mac's first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectGroup {
    pub name: String,
    pub cwds: Vec<Folder>,
}

impl ProjectGroup {
    /// One machine holds two folders of this name: the selector lists them apart.
    pub fn split(&self) -> bool {
        self.cwds.windows(2).any(|w| w[0].machine == w[1].machine)
    }
}

/// Every project among `rows` by name, a row without a folder adding none.
pub fn groups(rows: &[SessionRow]) -> Vec<ProjectGroup> {
    let mut by: BTreeMap<&str, BTreeSet<Folder>> = BTreeMap::new();
    for r in rows {
        let cwds = by.entry(r.project.as_str()).or_default();
        cwds.extend(Folder::of(r));
    }
    let mut out: Vec<ProjectGroup> =
        by.into_iter().map(|(name, cwds)| ProjectGroup { name: name.to_owned(), cwds: cwds.into_iter().collect() }).collect();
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
        cwds: g.cwds.iter().filter(|c| c.path.to_lowercase().contains(&query)).cloned().collect(),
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
        ProjectPick::Space(_) | ProjectPick::Project(_) | ProjectPick::Other { .. } => false,
    };
    if narrowed.iter().any(holds) {
        return narrowed;
    }
    let Some(from) = all.iter().find(|g| holds(g)) else { return narrowed };
    let kept = match pick {
        ProjectPick::Dir(dir) => vec![dir.clone()],
        _ => from.cwds.clone(),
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
    /// A remote folder's machine.
    pub detail: Option<String>,
}

/// The selector's rows for `query`: `none` while nothing is typed, then each project by its name, or by its folders
/// under its name where one machine holds two of them; the `selected` row pinned on top. A shared name stays split
/// when a path query keeps one of its folders, so `work/mono` picks that one folder.
pub fn choices(groups: &[ProjectGroup], selected: Option<&ProjectPick>, query: &str, none: &str, places: &Places) -> Vec<ProjectChoice> {
    let row = |pick, label, folder, section| ProjectChoice { pick, label, folder, section, divider: false, detail: None };
    let shared: BTreeSet<&str> = groups.iter().filter(|g| g.split()).map(|g| g.name.as_str()).collect();
    let mut rows = Vec::new();
    if query.trim().is_empty() {
        rows.push(row(None, none.to_owned(), None, None));
    }
    for g in matching(groups, query) {
        if shared.contains(g.name.as_str()) {
            rows.extend(g.cwds.iter().map(|c| ProjectChoice {
                detail: places.labels.get(&c.machine).cloned(),
                ..row(
                    Some(ProjectPick::Dir(c.clone())),
                    abbreviate(&c.path, places.home(&c.machine)),
                    Some(c.path.clone()),
                    Some(g.name.clone()),
                )
            }));
        } else {
            rows.push(row(Some(ProjectPick::Name(g.name.clone())), g.name.clone(), g.cwds.first().map(|c| c.path.clone()), None));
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
pub fn pick_label(pick: &ProjectPick, groups: &[ProjectGroup], places: &Places, projects: &ProjectsDoc) -> String {
    match pick {
        ProjectPick::Name(name) => name.clone(),
        ProjectPick::Space(space) => capitalized(space),
        ProjectPick::Project(id) => {
            let unknown = if projects.error.is_some() { "Registry unreadable" } else { "Unknown workspace" };
            Project::find(projects, id).map_or_else(|| unknown.to_owned(), |p| p.name().name)
        }
        ProjectPick::Other { space: None } => "Other".to_owned(),
        ProjectPick::Other { space: Some(space) } => format!("Other{BETWEEN}{}", capitalized(space)),
        ProjectPick::Dir(dir) => match groups.iter().find(|g| g.cwds.contains(dir)) {
            Some(g) if g.split() => format!("{} · {}", g.name, places.show(dir)),
            _ => places.show(dir),
        },
    }
}
