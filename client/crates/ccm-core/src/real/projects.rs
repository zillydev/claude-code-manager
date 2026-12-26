//! Local registry actions, change notifications and first-title naming.
mod convert;

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ccm_domain::backend::projects::{ProjectAction, ProjectActionOutcome, ProjectsCommand, ProjectsDoc, WorkspacePrep, WorkspaceRecord};
use ccm_domain::{Event, SessionId, SessionRow};
use claude_code_manager_core::registry::{AliasConflict, ArchiveResult, Edit, Registry, RegistryStore};
use uuid::Uuid;

use crate::hosts::MovedTo;
use crate::persist::ConfigDir;
use crate::util::lock;

use super::client::Shared;

pub(super) struct Projects {
    store: RegistryStore,
    path: PathBuf,
    seen: Mutex<Seen>,
    /// The actions waiting behind the one that runs on each workspace or repo, by its id.
    lanes: Mutex<BTreeMap<String, VecDeque<Waiting>>>,
}

/// An action and the client whose ask it answers.
type Waiting = (Arc<Shared>, u64, ProjectAction);

/// The registry as last read.
#[derive(Default)]
struct Seen {
    signature: Option<Signature>,
    doc: Option<Arc<ProjectsDoc>>,
    /// The last naming failure reported, so a poll never repeats it.
    complaint: Option<String>,
}

/// What tells one state of the file from another without reading it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Signature {
    File { mtime: (i64, i64), len: u64, ino: u64 },
    Absent,
    Unreadable(io::ErrorKind),
}

impl Signature {
    fn of(path: &Path) -> Signature {
        match std::fs::metadata(path) {
            Ok(m) => Signature::File { mtime: (m.mtime(), m.mtime_nsec()), len: m.len(), ino: m.ino() },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Signature::Absent,
            Err(e) => Signature::Unreadable(e.kind()),
        }
    }
}

/// Reads the registry afresh, since a session is started in a missing folder at most once after its workspace moved.
pub(super) fn moved_to(dir: &ConfigDir) -> MovedTo {
    let store = RegistryStore::new(dir.path());
    Arc::new(move |cwd| store.load().and_then(|reg| reg.moved_to(cwd)).map_err(|e| format!("{e:#}")))
}

impl Projects {
    pub(super) fn new(dir: &ConfigDir) -> Projects {
        Projects { store: RegistryStore::new(dir.path()), path: dir.registry_json(), seen: Mutex::default(), lanes: Mutex::default() }
    }

    /// What waits next in `lane`, which is free again when nothing does.
    fn after(&self, lane: &str) -> Option<Waiting> {
        let mut lanes = lock(&self.lanes);
        let next = lanes.get_mut(lane)?.pop_front();
        if next.is_none() {
            lanes.remove(lane);
        }
        next
    }

    fn load(&self) -> Result<Registry, String> {
        self.store.load().map_err(|e| format!("{e:#}"))
    }

    fn apply(&self, action: ProjectAction) -> Result<ProjectActionOutcome, String> {
        let id = |s: &str| Uuid::parse_str(s).map_err(|_| format!("invalid workspace id {s}"));
        let edit = |workspace: &str, edit: Edit<'_>| match self.store.edit(id(workspace)?, edit) {
            Ok(_) => Ok(ProjectActionOutcome::Done),
            Err(e) => match e.downcast_ref::<AliasConflict>() {
                Some(c) => {
                    Ok(ProjectActionOutcome::AliasTaken { alias: c.alias.clone(), owner: c.owner.to_string(), owner_name: c.name.clone() })
                }
                None => Err(format!("{e:#}")),
            },
        };
        match action {
            ProjectAction::CreateWorkspace { space, repo, kind } => {
                let (id, w) = match repo {
                    Some(repo) => self.store.create_kind_with_repo(&space, &repo, kind.as_deref()),
                    None => self.store.create_kind(&space, "", &[], kind.as_deref()),
                }
                .map_err(|e| format!("{e:#}"))?;
                Ok(ProjectActionOutcome::Prepared { workspace: WorkspacePrep { id: id.to_string(), path: w.path.display().to_string() } })
            }
            ProjectAction::SetKind { workspace, kind } => {
                self.store.set_kind(id(&workspace)?, &kind).map_err(|e| format!("{e:#}"))?;
                Ok(ProjectActionOutcome::Done)
            }
            ProjectAction::SetLinkedRepo { workspace, repo } => {
                let workspace = id(&workspace)?;
                match repo {
                    Some(repo) => self.store.link_repo(workspace, &repo),
                    None => self.store.unlink_repo(workspace),
                }
                .map_err(|e| format!("{e:#}"))?;
                Ok(ProjectActionOutcome::Done)
            }
            ProjectAction::Rename { workspace, name } => edit(&workspace, Edit::Rename(&name)),
            ProjectAction::AddAlias { workspace, alias } => edit(&workspace, Edit::AddAliases(&[alias])),
            ProjectAction::RemoveAlias { workspace, alias } => edit(&workspace, Edit::RemoveAliases(&[alias])),
            ProjectAction::Unarchive { workspace } => {
                let restored = self.store.unarchive(id(&workspace)?).map_err(|e| format!("{e:#}"))?;
                if restored.warnings.is_empty() {
                    Ok(ProjectActionOutcome::Done)
                } else {
                    Ok(ProjectActionOutcome::Restored { warnings: restored.warnings })
                }
            }
            ProjectAction::SetRepoArchived { repo, archived } => {
                let known = self.load()?.repos.into_iter().find(|(id, _)| id.to_string() == repo);
                let (_, known) = known.ok_or_else(|| format!("unknown repo {repo}"))?;
                self.store.archive_repo(&known.space, &repo, archived).map_err(|e| format!("{e:#}"))?;
                Ok(ProjectActionOutcome::Done)
            }
            ProjectAction::Archive { workspace, force } => {
                match self.store.archive(id(&workspace)?, force).map_err(|e| format!("{e:#}"))? {
                    ArchiveResult::MissingSection { path, section } => {
                        Ok(ProjectActionOutcome::MissingSection { path: path.display().to_string(), section })
                    }
                    ArchiveResult::Unsafe(copies) => Ok(ProjectActionOutcome::UnsafeCopies {
                        blockers: copies
                            .into_iter()
                            .map(|b| ccm_domain::backend::projects::CopyBlocker {
                                repo: b.repo,
                                folder: b.folder.display().to_string(),
                                reason: b.reason,
                            })
                            .collect(),
                    }),
                    ArchiveResult::Archived(..) => Ok(ProjectActionOutcome::Done),
                    ArchiveResult::Blocked(todos) => Ok(ProjectActionOutcome::ArchiveBlocked { blockers: convert::blockers(todos) }),
                }
            }
        }
    }
}

/// The workspace or repo whose actions run in the order they were asked for; a workspace not made yet has none.
fn lane(action: &ProjectAction) -> Option<&str> {
    match action {
        ProjectAction::CreateWorkspace { .. } => None,
        ProjectAction::SetKind { workspace, .. }
        | ProjectAction::SetLinkedRepo { workspace, .. }
        | ProjectAction::Rename { workspace, .. }
        | ProjectAction::AddAlias { workspace, .. }
        | ProjectAction::RemoveAlias { workspace, .. }
        | ProjectAction::Archive { workspace, .. }
        | ProjectAction::Unarchive { workspace } => Some(workspace),
        ProjectAction::SetRepoArchived { repo, .. } => Some(repo),
    }
}

/// The active workspaces still waiting for a name.
fn untitled(doc: &ProjectsDoc) -> impl Iterator<Item = &WorkspaceRecord> {
    doc.workspaces.iter().filter(|p| p.archived_at_ms.is_none() && p.name.is_empty())
}

impl Shared {
    /// The registry now. It is read again only when its file changed since the last look, or was broken then, and sent
    /// to every window when that changed what it says.
    pub(super) fn sync_projects(&self) -> Arc<ProjectsDoc> {
        let mut seen = lock(&self.projects.seen);
        // Taken before the read, so a write landing during it is read at the next look.
        let signature = Signature::of(&self.projects.path);
        if seen.signature == Some(signature)
            && let Some(doc) = seen.doc.as_ref().filter(|doc| doc.error.is_none())
        {
            return Arc::clone(doc);
        }
        let doc = Arc::new(convert::doc(self.projects.load()));
        seen.signature = Some(signature);
        if seen.doc.as_ref() != Some(&doc) {
            seen.doc = Some(Arc::clone(&doc));
            self.broadcast.push([Event::Projects((*doc).clone())]);
        }
        doc
    }

    pub(super) fn projects_command(self: &Arc<Self>, command: ProjectsCommand) {
        let (ask, action) = match command {
            ProjectsCommand::Load => {
                let doc = self.sync_projects();
                return self.push([Event::Projects((*doc).clone())]);
            }
            ProjectsCommand::Act { ask, action } => (ask, action),
        };
        // Any of them can wait on a lock another command holds through seconds of git.
        let Some(lane) = lane(&action).map(str::to_owned) else {
            return self.off_worker("ccm-registry", move |shared| shared.apply_workspace_action(ask, action));
        };
        match lock(&self.projects.lanes).entry(lane.clone()) {
            Entry::Occupied(mut behind) => return behind.get_mut().push_back((Arc::clone(self), ask, action)),
            Entry::Vacant(free) => drop(free.insert(VecDeque::new())),
        }
        let first = (Arc::clone(self), ask, action);
        self.off_worker("ccm-registry", move |shared| {
            let mut next = Some(first);
            while let Some((client, ask, action)) = next {
                client.apply_workspace_action(ask, action);
                next = shared.projects.after(&lane);
            }
        });
    }

    fn apply_workspace_action(&self, ask: u64, action: ProjectAction) {
        let outcome = self.projects.apply(action).unwrap_or_else(|error| ProjectActionOutcome::Failed { error });
        self.sync_projects();
        self.push([Event::ProjectAction { ask, outcome }]);
    }

    /// `session`'s CLI named it `title`: so is the untitled workspace it runs in. Found and named on a thread of its own,
    /// as this is called where the hosts' events are handled and both wait on locks a slow disk can hold.
    pub(super) fn name_workspace_of(self: &Arc<Self>, session: &SessionId, title: &str) {
        let waiting = lock(&self.projects.seen).doc.as_ref().is_some_and(|doc| untitled(doc).next().is_some());
        if !waiting {
            return;
        }
        let (session, title) = (session.clone(), title.to_owned());
        self.off_worker("ccm-name-workspace", move |shared| {
            let cwd = shared
                .watch
                .created(&session)
                .or_else(|| shared.hosts.admission(&session).map(|(_, cwd, _)| cwd))
                .or_else(|| shared.listed(&session).and_then(|row| row.cwd));
            if let Some(cwd) = cwd {
                shared.name_workspace(&cwd, &title);
            }
        });
    }

    /// Names each untitled workspace after a session of `rows` in it whose title its CLI generated, the one longest
    /// unchanged first. It covers the CLIs that announce no name and sessions run outside the app.
    pub(super) fn name_workspaces(&self, rows: &[SessionRow], doc: &ProjectsDoc) {
        if untitled(doc).next().is_none() {
            return;
        }
        let mut looked = BTreeSet::new();
        for row in rows.iter().rev().filter(|r| r.has_generated_title) {
            let Some(cwd) = row.cwd.as_deref().filter(|cwd| looked.insert(*cwd)) else { continue };
            let Ok(real) = Path::new(cwd).canonicalize() else { continue };
            let owner = doc.owner(&real.to_string_lossy());
            if owner.is_some_and(|p| untitled(doc).any(|u| u.id == p.id)) {
                self.name_workspace(cwd, &row.title);
            }
        }
    }

    fn name_workspace(&self, cwd: &str, title: &str) {
        match self.projects.store.name_untitled(Path::new(cwd), title) {
            Ok(Some(_)) => drop(self.sync_projects()),
            Ok(None) => {}
            Err(e) => {
                let why = format!("naming the workspace at {cwd}: {e:#}");
                let mut seen = lock(&self.projects.seen);
                if seen.complaint.as_ref() != Some(&why) {
                    eprintln!("ccm-core: {why}");
                    seen.complaint = Some(why);
                }
            }
        }
    }
}
