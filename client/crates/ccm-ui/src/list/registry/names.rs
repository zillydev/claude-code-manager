//! What a repo or a workspace of the registry is called, and what a session's project is.

use ccm_domain::SessionRow;
pub use ccm_domain::backend::projects::{BETWEEN, kind_name, new_name};
use ccm_domain::backend::projects::{Place, ProjectsDoc, RepoRecord, WorkspaceRecord};
use ccm_domain::pick::ProjectPick;

/// A project's name as it draws: what places it, then its own name, which is italic while it is untitled.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Label {
    pub prefix: Option<String>,
    pub name: String,
    pub untitled: bool,
}

impl Label {
    pub fn plain(name: impl Into<String>) -> Label {
        Label { name: name.into(), ..Label::default() }
    }

    pub fn text(&self) -> String {
        match &self.prefix {
            Some(prefix) => format!("{prefix}{BETWEEN}{}", self.name),
            None => self.name.clone(),
        }
    }
}

/// A space's or a type's name where it starts a line: `work` is `Work`.
pub fn capitalized(space: &str) -> String {
    let mut chars = space.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// What an id in the selector names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Project<'a> {
    Repo(&'a RepoRecord),
    Workspace(&'a WorkspaceRecord),
}

impl<'a> Project<'a> {
    pub fn find(doc: &'a ProjectsDoc, id: &str) -> Option<Project<'a>> {
        doc.workspace(id).map(Project::Workspace).or_else(|| doc.repo(id).map(Project::Repo))
    }

    /// Every one a menu lists: a knowledge base never is.
    pub fn listed(doc: &'a ProjectsDoc) -> impl Iterator<Item = Project<'a>> {
        let repos = doc.repos.iter().filter(|r| !doc.is_kb(r)).map(Project::Repo);
        repos.chain(doc.workspaces.iter().map(Project::Workspace))
    }

    pub fn id(self) -> &'a str {
        match self {
            Project::Repo(r) => &r.id,
            Project::Workspace(w) => &w.id,
        }
    }

    pub fn space(self) -> &'a str {
        match self {
            Project::Repo(r) => &r.space,
            Project::Workspace(w) => &w.space,
        }
    }

    pub fn path(self) -> &'a str {
        match self {
            Project::Repo(r) => &r.path,
            Project::Workspace(w) => &w.path,
        }
    }

    pub fn aliases(self) -> &'a [String] {
        match self {
            Project::Repo(r) => &r.aliases,
            Project::Workspace(w) => &w.aliases,
        }
    }

    pub fn archived_at_ms(self) -> Option<i64> {
        match self {
            Project::Repo(r) => r.archived_at_ms,
            Project::Workspace(w) => w.archived_at_ms,
        }
    }

    pub fn created_at_ms(self) -> i64 {
        match self {
            Project::Repo(r) => r.created_at_ms,
            Project::Workspace(w) => w.created_at_ms,
        }
    }

    /// Put away: archived itself, or listed under an archived repo.
    pub fn tucked(self, doc: &ProjectsDoc) -> bool {
        match self {
            Project::Repo(r) => r.archived_at_ms.is_some(),
            Project::Workspace(w) => doc.tucked(w),
        }
    }

    /// Its own name, with nothing that places it.
    pub fn name(self) -> Label {
        match self {
            Project::Repo(r) => Label::plain(r.name.clone()),
            Project::Workspace(w) => Label { untitled: w.name.is_empty(), ..Label::plain(w.shown_name()) },
        }
    }

    /// Its name after what places it, less what `filter` already says.
    pub fn label(self, doc: &ProjectsDoc, filter: Option<&ProjectPick>) -> Label {
        match self {
            Project::Repo(_) => self.name(),
            Project::Workspace(w) => workspace_label(doc, w, filter),
        }
    }

    /// The repo it is listed under.
    pub fn under(self, doc: &'a ProjectsDoc) -> Option<&'a RepoRecord> {
        match self {
            Project::Repo(_) => None,
            Project::Workspace(w) => doc.repo_of(w),
        }
    }

    /// Its name after the repo it is listed under, else after its space, for where nothing else says either.
    pub fn placed(self, doc: &ProjectsDoc) -> Label {
        let place = self.under(doc).map_or_else(|| capitalized(self.space()), |r| r.name.clone());
        Label { prefix: Some(place), ..self.name() }
    }

    /// What a sentence calls it: its name, placed when it has none of its own or shares it.
    pub fn called(self, doc: &ProjectsDoc) -> String {
        let own = self.name();
        let shared = || Project::listed(doc).any(|p| p.id() != self.id() && p.name().name == own.name);
        if own.untitled || shared() { self.placed(doc).text() } else { own.name }
    }

    /// Whether `query` (lowercase) is in its `label`, an alias or, with a `/`, its path.
    pub fn matches(self, label: &Label, query: &str) -> bool {
        let holds = |text: &str| text.to_lowercase().contains(query);
        holds(&label.text()) || self.aliases().iter().any(|a| holds(a)) || self.stands_in(query)
    }

    /// Whether `query` (lowercase) names folders of its path, which takes a `/`: a plain word would find everything in a
    /// space whose folder it names.
    pub fn stands_in(self, query: &str) -> bool {
        query.contains('/') && self.path().to_lowercase().contains(query)
    }
}

/// Workspace `w`'s label outside the selector: its repo before one listed under a repo, its space before an untitled one
/// nothing else places. A prefix `filter` already says is dropped.
pub fn workspace_label(doc: &ProjectsDoc, w: &WorkspaceRecord, filter: Option<&ProjectPick>) -> Label {
    let own = Project::Workspace(w).name();
    if let Some(repo) = doc.repo_of(w) {
        let said = matches!(filter, Some(ProjectPick::Project(id))
            if *id == repo.id || doc.workspace(id).and_then(|picked| doc.repo_of(picked)).is_some_and(|r| r.id == repo.id));
        return Label { prefix: (!said).then(|| repo.name.clone()), ..own };
    }
    let said = matches!(filter, Some(ProjectPick::Space(space)) if *space == w.space);
    Label { prefix: (own.untitled && !said).then(|| capitalized(&w.space)), ..own }
}

/// What the project `row` ran in is called, its folder standing at `place`: outside every workspace, its folder's name.
pub fn row_label(doc: &ProjectsDoc, place: Place<'_>, row: &SessionRow, filter: Option<&ProjectPick>) -> Label {
    match place {
        Place::Workspace(w) => workspace_label(doc, w, filter),
        Place::Stray | Place::Hidden => Label::plain(row.project.clone()),
    }
}
