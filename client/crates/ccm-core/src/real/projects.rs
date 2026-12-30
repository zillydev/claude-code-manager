//! Local registry actions, change notifications and first-title naming.
pub(super) mod convert;

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ccm_domain::backend::projects::{ProjectAction, ProjectActionOutcome, ProjectsCommand, ProjectsDoc, WorkspacePrep, WorkspaceRecord};
use ccm_domain::{Event, SessionId, SessionRow};
use claude_code_manager_core::registry::{
    AliasConflict, ArchiveOptions, ArchiveResult, Edit, NewWorkspace, Registry, RegistryStore, Space,
};
use uuid::Uuid;

use crate::hosts::MovedTo;
use crate::persist::ConfigDir;
use crate::util::lock;

use super::client::Shared;
use super::signature::Signature;

type Reserve = Box<dyn Fn(String) -> Result<Box<dyn Send>, String> + Send + Sync>;

pub(super) struct Projects {
    reserve: std::sync::OnceLock<Reserve>,
    store: RegistryStore,
    todos: claude_code_manager_core::todos::TodoStore,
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
    /// The automations then, by workspace.
    automations: Arc<BTreeSet<String>>,
    /// The spaces then, and the type each keeps for automations, which its harness can change without the registry.
    spaces: BTreeMap<String, Space>,
    kinds: BTreeMap<String, String>,
    /// The folders that decide which worktrees are open, and whether each was there.
    folders: Vec<(PathBuf, bool)>,
    doc: Option<Arc<ProjectsDoc>>,
    /// The last naming failure reported, so a poll never repeats it.
    complaint: Option<String>,
}

/// Reads the registry afresh, since a session is started in a missing folder at most once after its workspace moved.
pub(super) fn moved_to(dir: &ConfigDir) -> MovedTo {
    let store = RegistryStore::new(dir.path());
    Arc::new(move |cwd| store.load().and_then(|reg| reg.moved_to(cwd)).map_err(|e| format!("{e:#}")))
}

impl super::HostEngine {
    pub fn set_archive_reserver(&self, reserve: Reserve) -> Result<(), String> {
        self.shared.projects.reserve.set(reserve).map_err(|_| "archive reserver already set".into())
    }
}

impl Projects {
    pub(super) fn new(dir: &ConfigDir) -> Projects {
        Projects {
            reserve: Default::default(),
            store: RegistryStore::new(dir.path()),
            todos: claude_code_manager_core::todos::TodoStore::new(dir.path()),
            path: dir.registry_json(),
            seen: Mutex::default(),
            lanes: Mutex::default(),
        }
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

    fn apply(&self, hosts: &crate::hosts::Hosts, action: ProjectAction) -> Result<ProjectActionOutcome, String> {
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
        if let ProjectAction::CheckArchive { workspace } | ProjectAction::Archive { workspace, force: false, .. } = &action {
            let todos = self.todos.archive_blockers(id(workspace)?).map_err(|e| format!("{e:#}"))?;
            if !todos.is_empty() {
                return Ok(ProjectActionOutcome::ArchiveBlocked { blockers: convert::blockers(todos) });
            }
        }
        match action {
            ProjectAction::CheckArchive { .. } => Ok(ProjectActionOutcome::Done),
            ProjectAction::CreateWorkspace { space, repo, kind, automation, creation } => {
                let creation = creation.map(|c| Uuid::parse_str(&c).map_err(|_| format!("invalid creation id {c}"))).transpose()?;
                let (repo, kind) = (repo.as_deref(), kind.as_deref().filter(|_| !automation));
                let new = NewWorkspace { space: &space, repo, kind, automation, creation, ..NewWorkspace::default() };
                let (id, w) = self.store.create_new(&new).map_err(|e| format!("{e:#}"))?;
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
            ProjectAction::Archive { workspace, force, pause } => {
                let lease = self.store.lease_archive(id(&workspace)?).map_err(|e| format!("{e:#}"))?;
                let _reservation: Box<dyn Send> = match self.reserve.get() {
                    Some(reserve) => reserve(workspace.clone())?,
                    None => Box::new(hosts.reserve_workspace(&workspace, None, std::iter::empty())?),
                };
                let options = ArchiveOptions { force, pause };
                match self.store.archive_with(&lease, options).map_err(|e| format!("{e:#}"))? {
                    ArchiveResult::Enabled => Ok(ProjectActionOutcome::AutomationEnabled),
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
        | ProjectAction::CheckArchive { workspace }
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
    /// The registry now. It is read again only when its file or a listed worktree's folder changed since the last look, or
    /// it was broken then, and sent to every window when that changed what it says.
    pub(super) fn sync_projects(&self) -> Arc<ProjectsDoc> {
        let automations = Arc::clone(&self.sync_automations().members);
        let mut guard = lock(&self.projects.seen);
        let seen = &mut *guard;
        // Taken before the read, so a write landing during it is read at the next look.
        let signature = Signature::of(&self.projects.path);
        if seen.signature == Some(signature)
            && seen.automations == automations
            && seen.kinds == convert::automation_kinds(&seen.spaces)
            && seen.folders.iter().all(|(folder, there)| folder.is_dir() == *there)
            && let Some(doc) = seen.doc.as_ref().filter(|doc| doc.error.is_none())
        {
            return Arc::clone(doc);
        }
        let registry = self.projects.load();
        seen.spaces = registry.as_ref().map(|r| r.spaces.clone()).unwrap_or_default();
        seen.kinds = convert::automation_kinds(&seen.spaces);
        seen.folders = registry.as_ref().map(convert::folders).unwrap_or_default();
        let doc = Arc::new(convert::doc(registry, &automations, &seen.kinds));
        (seen.signature, seen.automations) = (Some(signature), automations);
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
        let archive = matches!(action, ProjectAction::Archive { .. });
        let outcome = self.projects.apply(&self.hosts, action).unwrap_or_else(|error| ProjectActionOutcome::Failed { error });
        self.sync_projects();
        if archive {
            self.sync_todos(false);
        }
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
