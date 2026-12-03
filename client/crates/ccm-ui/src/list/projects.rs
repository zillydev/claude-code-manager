//! The project selector: projects grouped by name, split into their folders only where two folders share a name; the
//! selected one pinned on top; type-to-filter by name or folder; and the one folder a pick names, which the Open in Zed
//! button and a new session use.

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

/// One entry of the selector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectChoice {
    pub pick: ProjectPick,
    pub name: String,
    /// The folder, `~` for home, when the name alone is ambiguous or names one folder.
    pub folder: Option<String>,
    pub sessions: usize,
}

/// A folder a project ran in (none for a row without one), and its count of sessions.
type Folder<'a> = (Option<&'a str>, usize);

/// Every project among `rows`, most recently used first: one choice per name, or one per folder for a name that more
/// than one folder shares.
pub fn choices(rows: &[SessionRow], home: Option<&str>) -> Vec<ProjectChoice> {
    let mut names: Vec<(&str, Vec<Folder<'_>>)> = Vec::new();
    for row in rows {
        let at = names.iter().position(|(n, _)| *n == row.project).unwrap_or_else(|| {
            names.push((row.project.as_str(), Vec::new()));
            names.len() - 1
        });
        let folders = &mut names[at].1;
        match folders.iter_mut().find(|(f, _)| *f == row.cwd.as_deref()) {
            Some((_, n)) => *n += 1,
            None => folders.push((row.cwd.as_deref(), 1)),
        }
    }
    let mut out = Vec::new();
    for (name, folders) in names {
        let shown = |f: Option<&str>| f.map(|f| abbreviate(f, home));
        match folders.as_slice() {
            [(folder, n)] => out.push(ProjectChoice {
                pick: ProjectPick::Name(name.to_owned()),
                name: name.to_owned(),
                folder: shown(*folder),
                sessions: *n,
            }),
            _ => out.extend(folders.iter().map(|(folder, n)| {
                let pick = folder.map_or_else(|| ProjectPick::Name(name.to_owned()), |f| ProjectPick::Dir(f.to_owned()));
                ProjectChoice { pick, name: name.to_owned(), folder: shown(*folder), sessions: *n }
            })),
        }
    }
    out
}

/// The choices the selector lists for `query`: the selected one pinned on top, then every other whose name or folder
/// holds the query, case-insensitively.
pub fn listed<'a>(choices: &'a [ProjectChoice], selected: Option<&ProjectPick>, query: &str) -> Vec<&'a ProjectChoice> {
    let query = query.trim().to_lowercase();
    let matches = |c: &ProjectChoice| {
        query.is_empty() || c.name.to_lowercase().contains(&query) || c.folder.as_deref().is_some_and(|f| f.to_lowercase().contains(&query))
    };
    let is_selected = |c: &ProjectChoice| Some(&c.pick) == selected;
    let pinned = choices.iter().filter(|c| is_selected(c) && matches(c));
    pinned.chain(choices.iter().filter(|c| !is_selected(c) && matches(c))).collect()
}

/// What the selector's button says for `pick`: its name, and its folder when the name alone is ambiguous.
pub fn pick_label(pick: &ProjectPick, choices: &[ProjectChoice], home: Option<&str>) -> String {
    match choices.iter().find(|c| c.pick == *pick) {
        Some(ProjectChoice { pick: ProjectPick::Dir(_), name, folder: Some(folder), .. }) => format!("{name} · {folder}"),
        Some(c) => c.name.clone(),
        None => match pick {
            ProjectPick::Name(name) => name.clone(),
            ProjectPick::Dir(dir) => abbreviate(dir, home),
        },
    }
}
