//! The Sessions tab's actions: pressing a row (plain, ⌘ and ⇧), the filters and the sort, new sessions and deleting the
//! picked sessions.

use ccm_domain::backend::MetaCommand;
use ccm_domain::backend::projects::Place;
use ccm_domain::{MachineId, Provider, SessionId, SessionKey};
use rune::{Mods, Tx};

use super::catalog::Deleted;
use super::chat::lazy::LazyTarget;
use super::deletes::DeleteAsk;
use super::menus::{MenuItem, PROJECTS, Pick, item_key};
use super::overlays::Surface;
use super::{Menu, State};
use crate::list::filter::range;
use crate::list::paths::absolute;
use crate::list::projects::Folder;
use crate::list::registry::Project;
use crate::list::{Column, ProjectPick, TimeWindow};

/// A new session a window asked for: the ask, and whether the shown start screen's prompt goes to it.
#[derive(Clone, Copy, Debug)]
pub(super) struct PendingNew {
    pub ask: u64,
    pub carries: bool,
}

impl State {
    /// How many listed sessions were forked or copied from `id`.
    pub fn children_of(&self, id: &SessionId) -> usize {
        self.children.get(id).copied().unwrap_or_default()
    }

    pub fn is_picked(&self, id: &SessionId) -> bool {
        self.selection.contains(id)
    }

    /// A press on a row: a plain one opens it and drops the pick; ⌘ adds it to the pick or takes it out (the first
    /// also picks the open session, as Finder does, while it shows); ⇧ picks the range from the last row picked, else
    /// from the open session.
    pub fn press_row(&mut self, id: &SessionId, mods: Mods) {
        if mods.shift {
            let anchor = self.anchor.clone().or_else(|| self.active.as_ref().map(|open| self.row_for(open)));
            let order: Vec<&SessionId> = self.visible().map(|r| &r.id).collect();
            let picked = range(&order, anchor.as_ref(), id);
            self.selection.extend(picked);
        } else if mods.cmd {
            if self.selection.is_empty()
                && let Some(open) = self.active.as_ref().map(|open| self.row_for(open))
                && open != *id
                && self.visible().any(|r| r.id == open)
            {
                self.selection.insert(open);
            }
            self.toggle_selected(id);
        } else {
            self.selection.clear();
            self.select(&self.opened_by(id));
        }
        self.anchor = Some(id.clone());
    }

    /// Adds `id` to the multi-selection, or takes it out.
    pub fn toggle_selected(&mut self, id: &SessionId) {
        if !self.selection.remove(id) {
            self.selection.insert(id.clone());
        }
    }

    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    /// The name box changed: the list follows.
    pub fn filters_changed(&mut self) {
        self.resort();
    }

    pub fn set_provider(&mut self, provider: Option<Provider>) {
        self.filters.provider = provider;
        self.resort();
    }

    pub fn set_machine(&mut self, machine: Option<MachineId>) {
        self.filters.machine = machine;
        self.resort();
    }

    pub fn set_project(&mut self, project: Option<ProjectPick>) {
        if self.on_automations() {
            self.automations.project = project;
            self.forget_picked_fold();
            return self.dismiss_refused_start();
        }
        self.filters.project = project;
        self.forget_picked_fold();
        self.dismiss_refused_start();
        self.default_unchecked = false;
        self.default_pending = None;
        self.resort();
    }

    pub fn toggle_tag(&mut self, tag: &str) {
        if !self.filters.tags.remove(tag) {
            self.filters.tags.insert(tag.to_owned());
        }
        self.resort();
    }

    pub fn set_window(&mut self, window: Option<TimeWindow>) {
        self.filters.window = window;
        self.resort();
    }

    /// A press on the sort header's `column`.
    pub fn sort_by(&mut self, column: Column) {
        self.sort = self.sort.pressed(column);
        self.resort();
    }

    /// The name box's ✕: its text gone and the field focused, the other filters kept.
    pub fn clear_filter_text(&mut self) {
        self.filters.text.clear();
        self.filters.text.focused = true;
        self.resort();
    }

    /// The ✕: every filter off, the name box emptied.
    pub fn clear_filters(&mut self) {
        self.filters.clear();
        self.default_unchecked = false;
        self.default_pending = None;
        self.resort();
    }

    /// The one folder the project filter names, which "+ New" starts in.
    pub fn filter_folder(&self) -> Option<Folder> {
        let folder = self.filters.project.as_ref()?.folder(&self.data.rows, &self.data.projects)?;
        let hidden = folder.machine == MachineId::Local && self.data.projects.place(&folder.path) == Place::Hidden;
        (!hidden).then_some(folder)
    }

    /// What "+ New" makes under a space's or a repo's filter: a workspace there, on its first send.
    pub fn lazy_target(&self) -> Option<LazyTarget> {
        let doc = &self.data.projects;
        match self.filters.project.as_ref()? {
            ProjectPick::Space(name) => doc.space(name).map(|s| LazyTarget::space(&s.name)),
            ProjectPick::Project(id) => doc
                .repo(id)
                .filter(|r| !doc.is_kb(r) && doc.space(&r.space).is_some_and(|s| s.starting_kind(true).is_some()))
                .map(LazyTarget::repo),
            _ => None,
        }
    }

    /// "+ New": the start screen in the one folder the project filter names, or for a new workspace under its space or
    /// repo; a project put away says so; else the popover asks where.
    pub fn new_session_here(&mut self, tx: &mut Tx) {
        if let Some(ProjectPick::Project(id)) = self.filters.project.clone()
            && let Some(p) = Project::find(&self.data.projects, &id)
            && let Some(blocker) = self.start_blocker(p).map(|p| p.id().to_owned())
        {
            return self.refuse_start(&blocker);
        }
        if let Some(target) = self.lazy_target() {
            return self.open_lazy(target);
        }
        match self.filter_folder() {
            Some(folder) => self.new_session_on(&folder.machine, &folder.path),
            None => self.open_new_folders(tx),
        }
    }

    /// The folder popover, its highlight on Settings' default project under All projects, else on the newest
    /// session's folder (a filtered project's own, which are all it lists).
    fn open_new_folders(&mut self, tx: &mut Tx) {
        self.open_menu(Menu::NewSession);
        if self.has_registry() {
            return;
        }
        let rows = &self.data.rows;
        let scope = self.filters.project.as_ref();
        let default = scope.is_none().then(|| ProjectPick::parse(&self.config().ui.default_project, &self.data.places())).flatten();
        let folders: Vec<Folder> = match &default {
            Some(ProjectPick::Dir(dir)) => vec![dir.clone()],
            Some(pick) => rows.iter().filter(|r| pick.admits(r, self.place_of(r), &self.data.projects)).filter_map(Folder::of).collect(),
            None => Vec::new(),
        };
        let newest: Vec<Folder> = rows
            .iter()
            .filter(|r| scope.is_none_or(|p| p.admits(r, self.place_of(r), &self.data.projects)))
            .find_map(Folder::of)
            .into_iter()
            .collect();
        let items = self.menu_items(Menu::NewSession);
        let at = |wanted: &[Folder], section: Option<&str>| {
            let hit = |i: &MenuItem| i.enabled && matches!(&i.pick, Pick::Folder(f) if wanted.contains(f));
            items.iter().position(|i| hit(i) && (section.is_none() || i.section.as_deref() == section))
        };
        // The default project's own row reads by its name; a recent folder's path is cut where such paths differ.
        let default = at(&folders, Some(PROJECTS)).or_else(|| at(&folders, None));
        self.menu.cursor = default.or_else(|| at(&newest, None)).unwrap_or_default();
        tx.scroll_into_view(item_key(self.menu.cursor));
    }

    /// A new session in `cwd` (a leading `~` expanded); the `SessionCreated` answering its ask opens its start screen
    /// here. A folder that is not absolute once expanded (`~bob/x`, a relative path) starts nothing.
    pub fn new_session(&mut self, cwd: &str) {
        self.new_session_on(&MachineId::Local, cwd);
    }

    /// The workspace or repo This Mac's folder `cwd` belongs to, however it is spelled: the registry keeps real paths.
    fn project_at(&self, cwd: &str) -> Option<Project<'_>> {
        let real = std::fs::canonicalize(cwd).map_or_else(|_| cwd.to_owned(), |path| path.display().to_string());
        let doc = &self.data.projects;
        doc.owner(&real).map(Project::Workspace).or_else(|| doc.repo_at(&real).map(Project::Repo))
    }

    /// A new session in `cwd` on `machine`, `~` meaning that machine's home. On This Mac a repo's main copy opens the
    /// start screen of a new workspace under it instead, and none starts where a `start_blocker` stands.
    pub fn new_session_on(&mut self, machine: &MachineId, cwd: &str) {
        self.start_in(machine, cwd, false);
    }

    /// `new_session_on`, where the shown start screen's prompt goes along when it `carries`.
    pub(super) fn start_in(&mut self, machine: &MachineId, cwd: &str, carries: bool) {
        let Some(cwd) = absolute(cwd, self.data.home_of(machine)).filter(|_| self.data.connected(machine)) else { return };
        if *machine == MachineId::Local
            && let Some(p) = self.project_at(&cwd)
        {
            if let Some(blocker) = self.start_blocker(p).map(|p| p.id().to_owned()) {
                return self.refuse_start(&blocker);
            }
            if let Project::Repo(r) = p {
                let target = LazyTarget::repo(r);
                match target.makes(&self.data.projects) {
                    Some(_) if carries => self.move_start(target),
                    Some(_) => self.open_lazy(target),
                    None => {}
                }
                return;
            }
        }
        self.dismiss_refused_start();
        let ask = self.shared.next_number();
        self.pending_new = Some(PendingNew { ask, carries });
        self.shared.new_session(machine, cwd, ask);
    }

    /// The session this window asked for exists: it opens, carrying the tags the list is filtered by and, when it
    /// `carries`, the start screen's prompt.
    pub(super) fn created(&mut self, session: SessionId, carries: bool) {
        if !self.filters.tags.is_empty() {
            let tags = self.filters.tags.iter().cloned().collect();
            self.shared.edit_meta(MetaCommand::SetTags { session: session.clone(), tags });
        }
        if carries { self.carry_to(&session) } else { self.select(&session) }
    }

    /// The open session when it is one just created and not listed yet: its folder.
    pub fn fresh_session(&self) -> Option<&str> {
        let active = self.active.as_ref()?;
        self.data.created.get(active).filter(|_| self.data.row(active).is_none()).map(|made| made.cwd.as_str())
    }

    /// The selection footer's Delete: asks first.
    pub fn ask_delete(&mut self) {
        if !self.selection.is_empty() {
            self.ask_delete_of(self.selection.iter().cloned().collect());
        }
    }

    /// Asks before deleting `sessions`.
    pub fn ask_delete_of(&mut self, sessions: Vec<SessionId>) {
        let targets = sessions.into_iter().map(|id| SessionKey { machine: self.data.machine_of(&id), id }).collect();
        self.overlays.open(Surface::ConfirmDelete(DeleteAsk { targets }));
    }

    /// Everything `ask` would delete now: each target still listed on the machine it was asked of, with the workers
    /// attached under it. An unlisted id can stand for another machine's deleted parent, whose orphans were not asked about.
    pub fn deleting(&self, ask: &DeleteAsk) -> Vec<SessionId> {
        let still = |t: &&SessionKey| self.data.row(&t.id).is_some_and(|r| r.machine == t.machine);
        let targets: Vec<SessionId> = ask.targets.iter().filter(still).map(|t| t.id.clone()).collect();
        self.delete_targets(&targets)
    }

    /// What the open delete confirm asks about.
    fn delete_ask(&self) -> Option<&DeleteAsk> {
        self.overlays.layers().iter().find_map(|l| match &l.surface {
            Surface::ConfirmDelete(ask) => Some(ask),
            _ => None,
        })
    }

    /// The confirm closes once nothing it asks about is left.
    pub(super) fn follow_delete_ask(&mut self) {
        if self.delete_ask().is_some_and(|ask| self.deleting(ask).is_empty()) {
            self.cancel_delete();
        }
    }

    /// The confirm's Delete, of the `sessions` it showed: each machine's part goes to it, and an unreachable machine's
    /// sessions are reported, not sent. A refusal or warning in the answer is reported here.
    pub fn confirm_delete(&mut self, mut sessions: Vec<SessionId>) {
        // Taken ahead of the refresh, which closes a confirm with nothing left to ask about.
        let Some(ask) = self.delete_ask().cloned() else { return };
        // Another window may have kept a worker or moved a session since this one last drew.
        self.refresh();
        let still = self.deleting(&ask);
        sessions.retain(|id| still.contains(id));
        self.cancel_delete();
        self.selection.retain(|id| !sessions.contains(id));
        let mut batches: std::collections::BTreeMap<MachineId, Vec<SessionId>> = std::collections::BTreeMap::new();
        let mut skipped = Vec::new();
        for id in sessions {
            let machine = self.data.machine_of(&id);
            if self.data.connected(&machine) {
                batches.entry(machine).or_default().push(id);
            } else {
                skipped.push((id, format!("{} is offline", self.data.label_of(&machine))));
            }
        }
        let reachable: Vec<SessionId> = batches.values().flatten().cloned().collect();
        self.deletes.ask_each(batches.into_values().collect(), skipped);
        if !reachable.is_empty() {
            self.shared.delete(reachable);
        }
    }

    pub fn cancel_delete(&mut self) {
        self.overlays.close_where(|s| matches!(s, Surface::ConfirmDelete(_)));
    }

    pub fn delete_report(&self) -> Option<&Deleted> {
        self.deletes.report()
    }

    pub fn dismiss_delete_report(&mut self) {
        self.deletes.dismiss();
    }

    /// The providers among `sessions`, in `Provider::ALL`'s order, for the confirm to say where each goes.
    pub fn providers_of(&self, sessions: &[SessionId]) -> Vec<Provider> {
        let among: Vec<Provider> = sessions.iter().filter_map(|id| self.data.row(id).map(|r| r.provider)).collect();
        Provider::ALL.into_iter().filter(|p| among.contains(p)).collect()
    }
}
