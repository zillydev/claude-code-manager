//! The Sessions tab's actions: pressing a row (plain, ⌘ and ⇧), the filters and the sort, Open in Zed, new sessions
//! and deleting the picked sessions.

use ccm_core::Command;
use ccm_domain::backend::MetaCommand;
use ccm_domain::{Provider, SessionId};
use rune::{Mods, Tx};

use super::catalog::{Deleted, Failure};
use super::menus::{MenuItem, PROJECTS, Pick, item_key};
use super::overlays::Surface;
use super::{Menu, State, ZED_FAILURE};
use crate::list::filter::range;
use crate::list::paths::{absolute, recent_folders};
use crate::list::{Column, ProjectPick, TimeWindow};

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
            let anchor = self.anchor.clone().or_else(|| self.active.clone());
            let order: Vec<&SessionId> = self.visible().map(|r| &r.id).collect();
            let picked = range(&order, anchor.as_ref(), id);
            self.selection.extend(picked);
        } else if mods.cmd {
            if self.selection.is_empty()
                && let Some(open) = self.active.clone().filter(|a| a != id && self.visible().any(|r| r.id == *a))
            {
                self.selection.insert(open);
            }
            self.toggle_selected(id);
        } else {
            self.selection.clear();
            self.select(id);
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
        self.relist();
    }

    pub fn set_provider(&mut self, provider: Option<Provider>) {
        self.filters.provider = provider;
        self.relist();
    }

    pub fn set_project(&mut self, project: Option<ProjectPick>) {
        self.filters.project = project;
        self.default_unchecked = false;
        self.relist();
    }

    pub fn toggle_tag(&mut self, tag: &str) {
        if !self.filters.tags.remove(tag) {
            self.filters.tags.insert(tag.to_owned());
        }
        self.relist();
    }

    pub fn set_window(&mut self, window: Option<TimeWindow>) {
        self.filters.window = window;
        self.relist();
    }

    /// A press on the sort header's `column`.
    pub fn sort_by(&mut self, column: Column) {
        self.sort = self.sort.pressed(column);
        self.relist();
    }

    /// The ✕: every filter off, the name box emptied.
    pub fn clear_filters(&mut self) {
        self.filters.clear();
        self.relist();
    }

    /// The one folder the project filter names, which Open in Zed opens.
    pub fn filter_folder(&self) -> Option<String> {
        self.filters.project.as_ref()?.folder(&self.data.rows)
    }

    pub fn open_in_zed(&mut self) {
        if let Some(dir) = self.filter_folder() {
            self.shared.send(Command::OpenInZed { dir });
        }
    }

    /// Open in Zed's last failure, until a fresh session list.
    pub fn zed_error(&self) -> Option<&Failure> {
        self.data.failure.as_ref().filter(|f| f.what == ZED_FAILURE)
    }

    /// "+ New": the start screen in the folder the project filter names, else the folder popover.
    pub fn new_session_here(&mut self, tx: &mut Tx) {
        match self.filter_folder() {
            Some(folder) => self.new_session(&folder),
            None => self.open_new_folders(tx),
        }
    }

    /// The folder popover, its highlight on Settings' default project under All projects, else on the newest
    /// session's folder (a filtered project's own, which are all it lists).
    fn open_new_folders(&mut self, tx: &mut Tx) {
        self.open_menu(Menu::NewSession);
        let rows = &self.data.rows;
        let scope = self.filters.project.as_ref();
        let default = scope.is_none().then(|| ProjectPick::parse(&self.config().ui.default_project, self.shared.home())).flatten();
        let folders: Vec<&str> = match &default {
            Some(ProjectPick::Dir(dir)) => vec![dir.as_str()],
            Some(pick) => rows.iter().filter(|r| pick.admits(r)).filter_map(|r| r.cwd.as_deref()).collect(),
            None => Vec::new(),
        };
        let newest = recent_folders(rows.iter().filter(|r| scope.is_none_or(|p| p.admits(r))), 1);
        let items = self.menu_items(Menu::NewSession);
        let at = |wanted: &[&str], section: Option<&str>| {
            let hit = |i: &MenuItem| matches!(&i.pick, Pick::Folder(f) if wanted.contains(&f.as_str()));
            items.iter().position(|i| hit(i) && (section.is_none() || i.section.as_deref() == section))
        };
        let newest: Vec<&str> = newest.iter().map(String::as_str).collect();
        // The default project's own row reads by its name; a recent folder's path is cut where such paths differ.
        let default = at(&folders, Some(PROJECTS)).or_else(|| at(&folders, None));
        self.menu.cursor = default.or_else(|| at(&newest, None)).unwrap_or_default();
        tx.scroll_into_view(item_key(self.menu.cursor));
    }

    /// A new session in `cwd` (a leading `~` expanded); the `SessionCreated` answering its ask opens its start screen
    /// here. A folder that is not absolute once expanded (`~bob/x`, a relative path) starts nothing.
    pub fn new_session(&mut self, cwd: &str) {
        let Some(cwd) = absolute(cwd, self.shared.home()) else { return };
        let ask = self.shared.next_number();
        self.pending_new = Some(ask);
        self.shared.new_session(cwd, ask);
    }

    /// The session this window asked for exists: it opens, carrying the tags the list is filtered by.
    pub(super) fn created(&mut self, session: SessionId) {
        if !self.filters.tags.is_empty() {
            let tags = self.filters.tags.iter().cloned().collect();
            self.shared.edit_meta(MetaCommand::SetTags { session: session.clone(), tags });
        }
        self.select(&session);
    }

    /// The open session when it is one just created and not listed yet: its folder.
    pub fn fresh_session(&self) -> Option<&str> {
        let active = self.active.as_ref()?;
        self.data.created.get(active).filter(|_| self.data.row(active).is_none()).map(|made| made.cwd.as_str())
    }

    /// The selection footer's Delete: asks first.
    pub fn ask_delete(&mut self) {
        if !self.selection.is_empty() {
            self.overlays.open(Surface::ConfirmDelete(self.selection.iter().cloned().collect()));
        }
    }

    /// The confirm's Delete: Claude's sessions go to the Trash, Agy's for good; the answer is reported here.
    pub fn confirm_delete(&mut self, sessions: Vec<SessionId>) {
        self.overlays.close_where(|s| matches!(s, Surface::ConfirmDelete(_)));
        self.selection.retain(|id| !sessions.contains(id));
        self.pending_delete = Some((sessions.clone(), self.data.deleted.clone()));
        self.delete_report = None;
        self.shared.send(Command::Delete { sessions });
    }

    pub fn cancel_delete(&mut self) {
        self.overlays.close_where(|s| matches!(s, Surface::ConfirmDelete(_)));
    }

    pub fn delete_report(&self) -> Option<&Deleted> {
        self.delete_report.as_deref()
    }

    pub fn dismiss_delete_report(&mut self) {
        self.delete_report = None;
    }

    /// The sessions a delete of `sessions` takes, and how many it leaves out: Codex's, which this client only reads.
    pub fn deletable(&self, sessions: &[SessionId]) -> (Vec<SessionId>, usize) {
        let (take, keep): (Vec<SessionId>, Vec<SessionId>) =
            sessions.iter().cloned().partition(|id| self.data.row(id).is_none_or(|r| r.provider.writes()));
        (take, keep.len())
    }

    /// The providers among `sessions`, for the confirm to say where each goes.
    pub fn providers_of(&self, sessions: &[SessionId]) -> (bool, bool) {
        let provider = |id: &SessionId| self.data.row(id).map(|r| r.provider);
        let claude = sessions.iter().any(|id| provider(id) == Some(Provider::Claude));
        let agy = sessions.iter().any(|id| provider(id) == Some(Provider::Agy));
        (claude, agy)
    }
}
