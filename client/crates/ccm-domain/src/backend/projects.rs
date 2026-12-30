//! The local registry snapshot and workspace actions shared by desktop windows.
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::Event;
use crate::{MachineId, SessionRow};

/// One reading of the registry. An unreadable file is named in `error` beside empty lists, and is never rewritten.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectsDoc {
    /// By name.
    pub spaces: Vec<SpaceView>,
    pub workspaces: Vec<WorkspaceRecord>,
    pub repos: Vec<RepoRecord>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceKind {
    pub key: String,
    pub title: String,
    pub by_repo: bool,
    pub default: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceView {
    pub kinds: Vec<WorkspaceKind>,
    pub name: String,
    pub root: String,
    pub harness: String,
    pub kb: Option<String>,
    /// The type its harness keeps for automations, if it names one. An older daemon never says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_kind: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoRecord {
    pub id: String,
    pub space: String,
    pub path: String,
    pub name: String,
    pub aliases: Vec<String>,
    pub archived_at_ms: Option<i64>,
    pub created_at_ms: i64,
    pub github_id: Option<String>,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRepo {
    pub repo: String,
    pub dir: String,
    pub branch: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceRecord {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub former_paths: Vec<String>,
    pub kind: String,
    pub id: String,
    pub space: String,
    pub path: String,
    pub name: String,
    pub aliases: Vec<String>,
    pub archived_at_ms: Option<i64>,
    pub created_at_ms: i64,
    /// The repo it is grouped under, whichever it has open.
    #[serde(default)]
    pub linked_repo: Option<String>,
    /// It runs on a schedule (`backend::automations`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub automation: bool,
    /// Its open worktrees, or once archived, the ones to restore.
    pub repos: Vec<WorkspaceRepo>,
    /// The repos it is done with, which still find it. An older daemon never says.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub landed_repos: Vec<String>,
}

fn is_false(set: &bool) -> bool {
    !set
}

/// What parts the repo or space that places a workspace from its name.
pub const BETWEEN: &str = " · ";

/// What a workspace's type is called, from its key.
pub fn kind_name(key: &str) -> String {
    key.replace('-', " ")
}

/// What an untitled workspace of type `key` goes by, and what making one is called.
pub fn new_name(key: &str) -> String {
    format!("New {}", kind_name(key))
}

impl WorkspaceRecord {
    /// Its name, or what it goes by while it has none.
    pub fn shown_name(&self) -> String {
        if self.name.is_empty() { new_name(&self.kind) } else { self.name.clone() }
    }
}

impl SpaceView {
    pub fn kind(&self, key: &str) -> Option<&WorkspaceKind> {
        self.kinds.iter().find(|k| k.key == key)
    }

    /// The types a workspace can start as from Sessions: a workspace of the automations' type is an automation.
    pub fn work_kinds(&self) -> impl Iterator<Item = &WorkspaceKind> {
        self.kinds.iter().filter(|k| self.automation_kind.as_ref() != Some(&k.key))
    }

    /// The type of work started here when nothing chooses one: under a repo, only the one grouped by repo.
    pub fn starting_kind(&self, in_repo: bool) -> Option<&WorkspaceKind> {
        if in_repo { self.kinds.iter().find(|k| k.by_repo) } else { self.kinds.iter().find(|k| k.default) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place<'a> {
    Workspace(&'a WorkspaceRecord),
    Stray,
    Hidden,
}

impl ProjectsDoc {
    pub fn place(&self, cwd: &str) -> Place<'_> {
        if let Some(w) = self.owner(cwd) {
            return Place::Workspace(w);
        }
        if self.repo_at(cwd).is_some() {
            return Place::Hidden;
        }
        Place::Stray
    }

    /// Where `row`'s folder stands: the registry describes This Mac alone.
    pub fn place_of(&self, row: &SessionRow) -> Place<'_> {
        let cwd = row.cwd.as_deref().filter(|_| row.machine == MachineId::Local);
        cwd.map_or(Place::Stray, |cwd| self.place(cwd))
    }

    pub fn space(&self, name: &str) -> Option<&SpaceView> {
        self.spaces.iter().find(|s| s.name == name)
    }

    pub fn workspace(&self, id: &str) -> Option<&WorkspaceRecord> {
        self.workspaces.iter().find(|w| w.id == id)
    }

    pub fn repo(&self, id: &str) -> Option<&RepoRecord> {
        self.repos.iter().find(|r| r.id == id)
    }

    pub fn is_kb(&self, r: &RepoRecord) -> bool {
        self.space(&r.space).and_then(|s| s.kb.as_ref()) == Some(&r.id)
    }

    /// The repo whose main copy `cwd` is, or whose knowledge base it is anywhere in.
    pub fn repo_at(&self, cwd: &str) -> Option<&RepoRecord> {
        let cwd = Path::new(cwd);
        self.repos.iter().find(|r| cwd == Path::new(&r.path) || cwd.starts_with(&r.path) && self.is_kb(r))
    }

    /// The repos open in `w` or landed from it, its space's knowledge base aside.
    pub fn repos_of<'a>(&'a self, w: &'a WorkspaceRecord) -> impl Iterator<Item = &'a RepoRecord> {
        let kb = self.space(&w.space).and_then(|s| s.kb.as_ref());
        let has = |id: &String| w.repos.iter().any(|link| link.repo == *id) || w.landed_repos.contains(id);
        self.repos.iter().filter(move |r| Some(&r.id) != kb && has(&r.id))
    }

    /// `w`'s type; none once the harness no longer defines it.
    pub fn kind_of(&self, w: &WorkspaceRecord) -> Option<&WorkspaceKind> {
        self.space(&w.space)?.kind(&w.kind)
    }

    /// Whether `w` can be listed under a repo: its type is grouped by repo, or it is an automation.
    pub fn takes_repo(&self, w: &WorkspaceRecord) -> bool {
        w.automation || self.kind_of(w).is_some_and(|k| k.by_repo)
    }

    /// The repo `w` is listed under: the one it is linked to, when it `takes_repo`, never a knowledge base.
    pub fn repo_of(&self, w: &WorkspaceRecord) -> Option<&RepoRecord> {
        if !self.takes_repo(w) {
            return None;
        }
        self.repo(w.linked_repo.as_ref()?).filter(|r| !self.is_kb(r))
    }

    /// The repos that find `w`: the one it is listed under, then the others open in it or landed from it.
    pub fn found_by<'a>(&'a self, w: &'a WorkspaceRecord) -> impl Iterator<Item = &'a RepoRecord> {
        let under = self.repo_of(w);
        under.into_iter().chain(self.repos_of(w).filter(move |r| under.is_none_or(|u| u.id != r.id)))
    }

    /// Put away: archived itself, or listed under an archived repo.
    pub fn tucked(&self, w: &WorkspaceRecord) -> bool {
        w.archived_at_ms.is_some() || self.repo_of(w).is_some_and(|r| r.archived_at_ms.is_some())
    }

    pub fn owner(&self, cwd: &str) -> Option<&WorkspaceRecord> {
        let mut owner = None;
        let mut longest = 0;
        for w in &self.workspaces {
            for path in std::iter::once(&w.path).chain(&w.former_paths) {
                let mut folder = Path::new(cwd).iter();
                let path = Path::new(path);
                if path.iter().all(|part| folder.next().is_some_and(|p| p.eq_ignore_ascii_case(part))) {
                    let depth = path.components().count();
                    if depth > longest {
                        longest = depth;
                        owner = Some(w);
                    } else if depth == longest {
                        owner = None;
                    }
                }
            }
        }
        owner
    }

    /// Whether a find's `in:<wanted>` keeps `row`: `wanted` is part of what its project goes by, in any case, or its whole
    /// folder's name, which another machine's list shows for a workspace.
    pub fn named(&self, row: &SessionRow, wanted: &str) -> bool {
        let wanted = wanted.to_lowercase();
        row.project.to_lowercase() == wanted || self.goes_by(row).iter().any(|name| name.to_lowercase().contains(&wanted))
    }

    /// What `row`'s project goes by: its workspace's label, aliases and repos, or its repo's names and its folder's. A
    /// folder named by an id has no name there.
    fn goes_by(&self, row: &SessionRow) -> Vec<String> {
        let of = |r: &RepoRecord| std::iter::once(r.name.clone()).chain(r.aliases.iter().cloned()).collect::<Vec<_>>();
        match self.place_of(row) {
            Place::Workspace(w) => {
                let name = w.shown_name();
                let around = self.repo_of(w).map(|r| r.name.as_str()).or_else(|| w.name.is_empty().then_some(w.space.as_str()));
                let mut all = vec![around.map_or_else(|| name.clone(), |around| format!("{around}{BETWEEN}{name}"))];
                all.extend(w.aliases.iter().cloned());
                all.extend(self.found_by(w).flat_map(of));
                all
            }
            Place::Hidden => {
                let repo = row.cwd.as_deref().and_then(|cwd| self.repo_at(cwd));
                let folder = Some(row.project.clone()).filter(|folder| repo.is_none_or(|r| !r.path.ends_with(folder.as_str())));
                repo.map(of).into_iter().flatten().chain(folder).collect()
            }
            Place::Stray => vec![row.project.clone()],
        }
    }

    pub fn space_at(&self, cwd: &str) -> Option<&SpaceView> {
        self.spaces.iter().filter(|s| Path::new(cwd).starts_with(&s.root)).max_by_key(|s| Path::new(&s.root).components().count())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyBlocker {
    pub repo: String,
    pub folder: String,
    pub reason: String,
}

impl CopyBlocker {
    /// The reason read beside the folder, whose path it need not spell again.
    pub fn reason_there(&self) -> String {
        self.reason.replace(&format!(" in {}", self.folder), "")
    }
}

/// An open todo that keeps a workspace from being archived.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Held {
    Scoped,
    Claimed { repo: Option<String>, session: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchiveBlocker {
    pub held: Held,
    pub id: String,
    pub title: String,
}

impl ArchiveBlocker {
    pub fn group(&self) -> &'static str {
        match self.held {
            Held::Scoped => "IN THIS WORKSPACE",
            Held::Claimed { .. } => "CLAIMED FROM ELSEWHERE",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspacePrep {
    pub id: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ProjectsCommand {
    /// Answered by `Event::Projects`, which also comes on its own whenever the registry changes.
    Load,
    /// Answered by `Event::ProjectAction` under the same `ask`, after `Event::Projects` when it changed the registry.
    Act { ask: u64, action: ProjectAction },
}

impl ProjectAction {
    /// Whether only a daemon with `wire::AUTOMATIONS` does what it says.
    pub fn needs_automations(&self) -> bool {
        matches!(self, Self::CreateWorkspace { automation: true, .. } | Self::Archive { pause: true, .. })
    }
}

impl ProjectsCommand {
    /// The answer to this command when it cannot run, so whoever asked stops waiting.
    pub fn refusal(&self, why: &str) -> Event {
        match self {
            ProjectsCommand::Load => Event::Failed { what: "projects".to_owned(), error: why.to_owned() },
            ProjectsCommand::Act { ask, .. } => {
                Event::ProjectAction { ask: *ask, outcome: ProjectActionOutcome::Failed { error: why.to_owned() } }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "act", rename_all = "snake_case")]
pub enum ProjectAction {
    CreateWorkspace {
        kind: Option<String>,
        space: String,
        repo: Option<String>,
        /// Makes it an automation, of the type the harness names for those. Needs `wire::AUTOMATIONS`.
        #[serde(default, skip_serializing_if = "is_false")]
        automation: bool,
        /// The app's own UUID for this creation: asked again under it, the workspace already made is the answer. An older
        /// daemon ignores it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        creation: Option<String>,
    },
    SetKind {
        workspace: String,
        kind: String,
    },
    /// Lists it under `repo`, or on its own with none. No checkout moves.
    SetLinkedRepo {
        workspace: String,
        repo: Option<String>,
    },
    /// A shared name cannot become an alias.
    Rename {
        workspace: String,
        name: String,
    },
    AddAlias {
        workspace: String,
        alias: String,
    },
    RemoveAlias {
        workspace: String,
        alias: String,
    },
    CheckArchive {
        workspace: String,
    },
    /// Force bypasses open todos, never unsafe checkouts.
    Archive {
        workspace: String,
        force: bool,
        /// Pauses an enabled automation first. Needs `wire::AUTOMATIONS`.
        #[serde(default, skip_serializing_if = "is_false")]
        pause: bool,
    },
    Unarchive {
        workspace: String,
    },
    /// Open todos never block it, and the main copy stays.
    SetRepoArchived {
        repo: String,
        archived: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ProjectActionOutcome {
    Prepared {
        workspace: WorkspacePrep,
    },
    /// The edit, archive or unarchive is stored.
    Done,
    /// `Archive` without `force`: nothing changed.
    ArchiveBlocked {
        blockers: Vec<ArchiveBlocker>,
    },
    /// `Archive` of an enabled automation without `pause`: nothing changed. Only a desktop with `wire::AUTOMATIONS`
    /// decodes it.
    AutomationEnabled,
    UnsafeCopies {
        blockers: Vec<CopyBlocker>,
    },
    Restored {
        warnings: Vec<String>,
    },
    /// A label held by another workspace blocks this rename or alias addition.
    AliasTaken {
        alias: String,
        owner: String,
        owner_name: String,
    },
    Failed {
        error: String,
    },
}

#[cfg(test)]
pub(crate) mod tests;
