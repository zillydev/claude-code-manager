//! What the project filter names, and how Settings' `ui.defaultProject` spells it.

use std::collections::BTreeMap;

use crate::backend::projects::{Place, ProjectsDoc};
use crate::{MachineId, SessionRow};

/// A folder on a machine.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Folder {
    pub machine: MachineId,
    pub path: String,
}

impl Folder {
    pub fn local(path: impl Into<String>) -> Folder {
        Folder { machine: MachineId::Local, path: path.into() }
    }

    /// The folder `row` ran in, if any.
    pub fn of(row: &SessionRow) -> Option<Folder> {
        let path = row.cwd.as_deref().filter(|c| !c.is_empty())?;
        Some(Folder { machine: row.machine.clone(), path: path.to_owned() })
    }
}

/// Each machine's home folder and each remote's name, for showing and reading folders.
#[derive(Clone, Debug, Default)]
pub struct Places {
    pub homes: BTreeMap<MachineId, String>,
    /// Remotes only: This Mac is never named.
    pub labels: BTreeMap<MachineId, String>,
}

impl Places {
    /// This Mac alone, at `home`.
    pub fn local(home: Option<&str>) -> Places {
        Places { homes: home.map(|h| (MachineId::Local, h.to_owned())).into_iter().collect(), labels: BTreeMap::new() }
    }

    pub fn home(&self, machine: &MachineId) -> Option<&str> {
        self.homes.get(machine).map(String::as_str)
    }

    /// `folder` as the user reads it: `~` for its machine's home, and a remote's name after it.
    pub fn show(&self, folder: &Folder) -> String {
        let path = abbreviate(&folder.path, self.home(&folder.machine));
        match self.labels.get(&folder.machine) {
            Some(label) => format!("{path} · {label}"),
            None => path,
        }
    }
}

/// `path` with a leading `~` (alone or before `/`) replaced by `home`; unchanged without a home or a leading `~`.
pub fn expand(path: &str, home: Option<&str>) -> String {
    let path = path.trim();
    match (home, path.strip_prefix('~')) {
        (Some(home), Some(rest)) if rest.is_empty() || rest.starts_with('/') => format!("{}{rest}", home.trim_end_matches('/')),
        _ => path.to_owned(),
    }
}

/// `path` with `home` at its start shown as `~`.
pub fn abbreviate(path: &str, home: Option<&str>) -> String {
    let Some(home) = home.map(|h| h.trim_end_matches('/')).filter(|h| !h.is_empty()) else { return path.to_owned() };
    match path.strip_prefix(home) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_owned(),
    }
}

/// What the project filter names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProjectPick {
    /// Every workspace of a space.
    Space(String),
    /// A workspace, or those listed under a repo, by id.
    Project(String),
    /// Sessions in no workspace, on any machine, or only those under one space's folders.
    Other { space: Option<String> },
    /// One folder.
    Dir(Folder),
    /// Every folder of a project label, on any machine, as settings written before the registry name it.
    Name(String),
}

impl ProjectPick {
    /// Reads `ui.defaultProject`: `space:<name>`, `project:<uuid>`, `other`, `other:<space>`, `name:<label>`,
    /// `dir:<folder>` or a remote's `dir@<machine>:<folder>` (a leading `~` expanded against that machine's home);
    /// anything else, or a machine not yet known, is none.
    pub fn parse(setting: &str, places: &Places) -> Option<ProjectPick> {
        if setting.trim() == "other" {
            return Some(ProjectPick::Other { space: None });
        }
        let dir = |machine: MachineId, value: &str| {
            let path = expand(value, places.home(&machine));
            ProjectPick::Dir(Folder { machine, path })
        };
        if let Some(rest) = setting.strip_prefix("dir@") {
            // A label may hold `:` itself, so the longest known label that the setting starts with names the machine.
            let mut labels: Vec<(&MachineId, &String)> = places.labels.iter().collect();
            labels.sort_by_key(|(_, l)| std::cmp::Reverse(l.len()));
            let (id, value) = labels.into_iter().find_map(|(id, l)| Some((id, rest.strip_prefix(l.as_str())?.strip_prefix(':')?)))?;
            return Some(value.trim()).filter(|v| !v.is_empty()).map(|v| dir(id.clone(), v));
        }
        let (kind, value) = setting.split_once(':')?;
        let value = Some(value.trim()).filter(|v| !v.is_empty())?;
        match kind {
            "space" => Some(ProjectPick::Space(value.to_owned())),
            "project" => Some(ProjectPick::Project(value.to_owned())),
            "other" => Some(ProjectPick::Other { space: Some(value.to_owned()) }),
            "dir" => Some(dir(MachineId::Local, value)),
            "name" => Some(ProjectPick::Name(value.to_owned())),
            _ => None,
        }
    }

    /// The `ui.defaultProject` value `parse` reads back.
    pub fn setting(&self, places: &Places) -> String {
        match self {
            ProjectPick::Space(name) => format!("space:{name}"),
            ProjectPick::Project(id) => format!("project:{id}"),
            ProjectPick::Other { space: None } => "other".to_owned(),
            ProjectPick::Other { space: Some(space) } => format!("other:{space}"),
            ProjectPick::Dir(Folder { machine, path }) => match places.labels.get(machine) {
                Some(label) => format!("dir@{label}:{path}"),
                None => format!("dir:{path}"),
            },
            ProjectPick::Name(name) => format!("name:{name}"),
        }
    }

    /// Whether the filter admits nothing without a registry to say what belongs to it.
    pub fn needs_registry(&self) -> bool {
        matches!(self, ProjectPick::Space(_) | ProjectPick::Project(_) | ProjectPick::Other { space: Some(_) })
    }

    /// Whether the filter shows `row`, whose folder stands at `place`. Roll-up picks exclude archived workspaces;
    /// picking a workspace or an archived repo directly still shows its sessions.
    pub fn admits(&self, row: &SessionRow, place: Place<'_>, projects: &ProjectsDoc) -> bool {
        let workspace = if let Place::Workspace(p) = place { Some(p) } else { None };
        match self {
            _ if place == Place::Hidden => false,
            ProjectPick::Space(name) => workspace.is_some_and(|p| p.space == *name && !projects.tucked(p)),
            ProjectPick::Project(id) => workspace.is_some_and(|p| {
                p.id == *id
                    || projects.repo_of(p).is_some_and(|r| r.id == *id && (r.archived_at_ms.is_some() || p.archived_at_ms.is_none()))
            }),
            ProjectPick::Other { space } => {
                let local = || row.cwd.as_deref().filter(|_| row.machine == MachineId::Local);
                let under = |space: &String| local().and_then(|cwd| projects.space_at(cwd)).is_some_and(|s| s.name == *space);
                place == Place::Stray && space.as_ref().is_none_or(under)
            }
            ProjectPick::Dir(dir) => row.machine == dir.machine && row.cwd.as_deref() == Some(dir.path.as_str()),
            ProjectPick::Name(name) => row.project == *name && workspace.is_none_or(|p| !projects.tucked(p)),
        }
    }

    /// The one folder this pick names: the picked folder, the picked workspace's own, archived or not, or the only one
    /// `rows` ran in under an old label.
    pub fn folder(&self, rows: &[SessionRow], projects: &ProjectsDoc) -> Option<Folder> {
        match self {
            ProjectPick::Dir(dir) => Some(dir.clone()),
            ProjectPick::Project(id) => projects.workspace(id).map(|p| Folder::local(p.path.clone())),
            ProjectPick::Space(_) | ProjectPick::Other { .. } => None,
            ProjectPick::Name(_) => {
                let mut folders = rows.iter().filter(|r| self.admits(r, projects.place_of(r), projects)).filter_map(Folder::of);
                let first = folders.next()?;
                folders.all(|f| f == first).then_some(first)
            }
        }
    }
}

#[cfg(test)]
mod tests;
