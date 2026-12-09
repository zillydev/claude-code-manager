//! The Sessions tab's actions: pressing a row (plain, ⌘ and ⇧), the filters and the sort, Open in Zed, new sessions
//! and deleting the picked sessions.

use ccm_core::Command;
use ccm_domain::backend::MetaCommand;
use ccm_domain::{Provider, SessionId};
use rune::Mods;

use super::catalog::{Deleted, Failure};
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

    /// Where "+ Claude" or "+ Agy" starts a session: the filtered folder, else Settings' default project's, else the
    /// newest session's, else home.
    pub fn new_session_folder(&self) -> Option<String> {
        let home = self.shared.home();
        let default = || ProjectPick::parse(&self.config().ui.default_project, home)?.folder(&self.data.rows);
        self.filter_folder().or_else(default).or_else(|| recent_folders(&self.data.rows, 1).pop()).or_else(|| home.map(str::to_owned))
    }

    /// A new `provider` session in `cwd` (a leading `~` expanded); the `SessionCreated` answering its ask opens it here.
    /// A folder that is not absolute once expanded (`~bob/x`, a relative path) starts nothing.
    pub fn new_session(&mut self, provider: Provider, cwd: &str) {
        let Some(cwd) = absolute(cwd, self.shared.home()) else { return };
        let ask = self.shared.next_number();
        self.pending_new = Some(ask);
        self.shared.send(Command::NewSession { provider, cwd, ask });
    }

    /// The CLI "+ New" starts: the last one picked from its ▾.
    pub fn new_provider(&self) -> Provider {
        self.config().ui.default_new_provider
    }

    /// The split button's main part: a session of the last-picked CLI where the list points.
    pub fn new_session_here(&mut self) {
        let provider = self.new_provider();
        if let Some(cwd) = self.new_session_folder() {
            self.new_session(provider, &cwd);
        }
    }

    /// A CLI picked from the split button's ▾: remembered for its main part, then started in the folder the project
    /// filter names, else its folders offered.
    pub fn pick_new_provider(&mut self, provider: Provider) {
        if provider != self.new_provider() {
            self.save_settings(|c| c.ui.default_new_provider = provider);
        }
        match self.filter_folder() {
            Some(folder) => self.new_session(provider, &folder),
            None => self.open_menu(Menu::NewSession(provider)),
        }
    }

    /// The session this window asked for exists: it opens, carrying the tags the list is filtered by.
    pub(super) fn created(&mut self, session: SessionId) {
        if !self.filters.tags.is_empty() {
            let tags = self.filters.tags.iter().cloned().collect();
            self.shared.edit_meta(MetaCommand::SetTags { session: session.clone(), tags });
        }
        self.select(&session);
    }

    /// The open session when it is one just created and not listed yet: its CLI and folder.
    pub fn fresh_session(&self) -> Option<(Provider, &str)> {
        let active = self.active.as_ref()?;
        let made = self.data.created.get(active).filter(|_| self.data.row(active).is_none())?;
        Some((made.provider, made.cwd.as_str()))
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

    /// The providers among `sessions`, for the confirm to say where each goes.
    pub fn providers_of(&self, sessions: &[SessionId]) -> (bool, bool) {
        let provider = |id: &SessionId| self.data.row(id).map(|r| r.provider);
        let claude = sessions.iter().any(|id| provider(id) == Some(Provider::Claude));
        let agy = sessions.iter().any(|id| provider(id) == Some(Provider::Agy));
        (claude, agy)
    }
}
