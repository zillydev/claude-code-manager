//! The project selector's popover over a registry: the space its pills browse, its rows, their folds, and the edits made
//! in place on them (the ⋯ menu, rename, aliases, type, linked repo, an archive's refusal). Every edit is a
//! `ProjectAction` the backend answers under its own ask (`asks`); the registry it sends back redraws the rows.

use std::collections::BTreeMap;

use ccm_domain::MachineId;
use ccm_domain::backend::projects::{ArchiveBlocker, CopyBlocker, Place, ProjectAction, WorkspaceKind, WorkspaceRecord};
use rune::{Key, KeyEvent, TextEdit, Tx};

use super::names::run_status;
use crate::tokens::glyphs::Status;

use super::menus::{Menu, Pick, item_key, navigate};
use super::{State, keys};
use crate::list::ProjectPick;
use crate::list::automations::moved_ms;
use crate::list::filter::last_turn_ms;
use crate::list::registry::{self, Counts, Folds, Label, PickerRow, Project, RowKind, Scope, Tallies, picker_rows, row_label};

mod asks;
mod blocked;
mod link;
pub use asks::{Asked, Report, Reports};
pub use link::{RepoChoice, repo_key};

/// What an edit in place is doing to its project's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inline {
    /// The ⋯ menu, its highlighted action.
    Menu { cursor: usize },
    /// The row is a field holding the new name; `refused` says why the last one was.
    Rename { refused: Option<String> },
    /// The row's aliases as chips over a field; `refused` says whose the last one typed is.
    Aliases { refused: Option<String> },
    /// The types the ⋯'s Change type offers, its highlighted one.
    Kinds { cursor: usize },
    /// The repos the ⋯'s Link to repo and Change repo offer, by the field over them, the highlighted one.
    Repos { cursor: usize },
    /// Something short of lost work refused an archive; `force` when Archive anyway has the keys rather than Keep
    /// workspace.
    Refused { why: Refusal, force: bool },
    /// Checkouts holding work kept nowhere else refused it, which nothing overrides.
    Unsafe { copies: Vec<CopyBlocker> },
    /// The names of the sessions still working in it, whose folders an archive would remove under them.
    Working { sessions: Vec<String> },
}

/// What refuses an archive that may still be forced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Todos(Vec<ArchiveBlocker>),
    /// It is an automation, enabled since the user asked.
    Enabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectEdit {
    Rename,
    Aliases,
    Kind,
    Link,
    Relink,
    Unlink,
    Archive,
    /// Archive of an automation that is enabled.
    PauseArchive,
    Unarchive,
}

impl ProjectEdit {
    pub fn key(self) -> &'static str {
        match self {
            ProjectEdit::Rename => "project-rename",
            ProjectEdit::Aliases => "project-aliases",
            ProjectEdit::Kind => "project-kind",
            ProjectEdit::Link => "project-link",
            ProjectEdit::Relink => "project-relink",
            ProjectEdit::Unlink => "project-unlink",
            ProjectEdit::Archive | ProjectEdit::PauseArchive => "project-archive",
            ProjectEdit::Unarchive => "project-unarchive",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ProjectEdit::Rename => "Rename",
            ProjectEdit::Aliases => "Edit aliases",
            ProjectEdit::Kind => "Change type",
            ProjectEdit::Link => "Link to repo",
            ProjectEdit::Relink => "Change repo",
            ProjectEdit::Unlink => "Unlink from repo",
            ProjectEdit::Archive => "Archive",
            ProjectEdit::PauseArchive => "Pause & archive",
            ProjectEdit::Unarchive => "Unarchive",
        }
    }
}

/// Why no session starts in a project's folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoStart {
    KnowledgeBase,
    /// Until it is brought back.
    Archived,
}

/// The open popover, fresh each time it opens.
#[derive(Clone, Debug, Default)]
pub struct Picker {
    /// The space its pill browses, which filters nothing.
    pub space: Option<String>,
    pub archived: bool,
    /// The archived matches' fold, until the query changes.
    matches: Option<bool>,
    /// The matching unregistered folders' fold, until the query changes.
    strays: bool,
    /// The project edited in place and how.
    pub inline: Option<(String, Inline)>,
    /// The popover opened on a pick, an edit moved or opened, or Archived toggled, so the list scrolls to it.
    reveal: bool,
    /// The workspace an answered edit put in another section or repo, until `follow_moved`.
    moved: Option<String>,
    /// Rename's or the aliases' field, or the one that finds a repo.
    pub field: TextEdit,
    /// The project just archived, which the footer offers to bring back.
    pub undo: Option<(String, String)>,
    pub reports: Reports,
}

/// The asks this window sent and not yet heard back from, and the folds it keeps between openings.
#[derive(Clone, Debug, Default)]
pub struct Projects {
    asked: BTreeMap<u64, Asked>,
    folds: Folds,
    /// The project a new session was last refused in, which a notice names.
    refused: Option<String>,
    /// What asks answered after the popover closed left to say, which a notice does until it is dismissed.
    reports: Reports,
}

impl State {
    /// The registry says something to select from; without one the selector lists folders.
    pub fn has_registry(&self) -> bool {
        !self.data.projects.spaces.is_empty()
    }

    /// Where `row`'s folder stands in the registry.
    pub fn place_of(&self, row: &ccm_domain::SessionRow) -> Place<'_> {
        self.data.place_of(row)
    }

    /// `row`'s project as the list and the header call it, without the prefix the project filter already says.
    pub fn project_label(&self, row: &ccm_domain::SessionRow) -> Label {
        row_label(&self.data.projects, self.place_of(row), row, self.filters.project.as_ref())
    }

    /// `row`'s project in full, where no filter says part of it.
    pub fn project_name(&self, row: &ccm_domain::SessionRow) -> String {
        row_label(&self.data.projects, self.place_of(row), row, None).text()
    }

    /// The project a session in This Mac's folder `cwd` belongs to, as `project_label` calls one.
    pub fn folder_label(&self, machine: &MachineId, cwd: &str) -> Label {
        let place = if *machine == MachineId::Local { self.data.projects.place(cwd) } else { Place::Stray };
        match place {
            Place::Workspace(w) => registry::workspace_label(&self.data.projects, w, self.filters.project.as_ref()),
            Place::Stray | Place::Hidden => Label::plain(cwd.trim_end_matches('/').rsplit('/').next().unwrap_or(cwd)),
        }
    }

    pub(super) fn tallies(&self) -> Tallies {
        if self.on_automations() {
            let mut tallies = Tallies::default();
            let asks = self.automation_asks();
            for (a, w) in self.automations().iter().filter_map(|a| Some((a, self.data.automated.workspace(&a.id)?))) {
                let runs = a.active.as_ref().map_or(Status::Idle, |r| run_status(r.status));
                let status = if asks.contains_key(a.id.as_str()) { Status::Waiting } else { runs };
                tallies.workspaces.entry(w.id.clone()).or_default().add(moved_ms(a).unwrap_or(w.created_at_ms), status);
                tallies.all += 1;
            }
            return tallies;
        }
        self.work_tallies()
    }

    /// The tallies of the work the Sessions tab lists, whichever tab is in front.
    pub(super) fn work_tallies(&self) -> Tallies {
        let mut tallies = Tallies::default();
        let provider = self.filters.provider;
        let rows = self.data.rows.iter().filter(|r| provider.is_none_or(|p| p == r.provider) && !self.workers.is_apart(&r.id));
        let (workers, sessions): (Vec<_>, Vec<_>) = rows.partition(|r| self.workers.graph().is_attached(&r.id));
        for row in sessions {
            tallies.add(row, self.place_of(row), last_turn_ms(row), self.row_status(row));
        }
        // Workers light only the folders sessions already listed, so they go last.
        for row in workers {
            tallies.add_worker(row, self.place_of(row), self.worker_status(row));
        }
        tallies
    }

    /// The selector's popover over a registry is open, from the sidebar's filter or a start screen's title.
    pub(super) fn picker_open(&self) -> bool {
        self.has_registry() && matches!(self.open_menu_kind(), Some(Menu::Project | Menu::Place))
    }

    /// What the open selector has picked: the filter, or where the start screen's session goes.
    fn picker_picked(&self) -> Option<ProjectPick> {
        if self.open_menu_kind() == Some(Menu::Place) { self.start_pick() } else { self.work_pick().cloned() }
    }

    /// The selector's rows as the popover stands.
    pub fn picker_rows(&self) -> Vec<PickerRow> {
        let placing = self.open_menu_kind() == Some(Menu::Place);
        let automations = self.on_automations() && !placing;
        let picked = self.picker_picked();
        let picker = &self.menu.picker;
        let query = self.menu.query.text.trim().to_lowercase();
        let folds = Folds { matches: picker.matches, strays: picker.strays, ..self.projects.folds.clone() };
        let scope = Scope {
            space: picker.space.as_deref(),
            query: &query,
            archived: picker.archived,
            picked: picked.as_ref(),
            folds: &folds,
            places: &self.data.places(),
            now_ms: self.shared.now_ms(),
            counts: if automations { Counts::Automations } else { Counts::Sessions },
        };
        let (doc, tallies) = if automations { (&self.data.automated, self.tallies()) } else { (&self.data.work, self.work_tallies()) };
        let mut rows = picker_rows(doc, &tallies, scope);
        // A session starts in one place, so the row for every space is the filter's alone.
        rows.retain(|r| !placing || r.kind != RowKind::All || r.pick.is_some());
        rows
    }

    /// The space that owns what is picked, when it is in the registry.
    fn picked_space(&self) -> Option<String> {
        let doc = &self.data.projects;
        let picked = self.picker_picked()?;
        let space = match &picked {
            ProjectPick::Space(space) | ProjectPick::Other { space: Some(space) } => Some(space.as_str()),
            ProjectPick::Project(id) => Project::find(doc, id).map(Project::space),
            ProjectPick::Dir(dir) if dir.machine == MachineId::Local => doc.space_at(&dir.path).map(|s| s.name.as_str()),
            ProjectPick::Other { space: None } | ProjectPick::Dir(_) | ProjectPick::Name(_) => None,
        }?;
        doc.space(space).map(|s| s.name.clone())
    }

    /// The popover opened: its folders fold away, a filter in a space opens on that space's pill, and the highlight
    /// starts on the picked row.
    pub(super) fn picker_opened(&mut self) {
        self.projects.folds.other = false;
        self.projects.folds.more.clear();
        self.menu.picker.space = self.picked_space();
        self.menu.cursor = self.picker_rows().iter().position(|r| r.checked).unwrap_or_default();
        self.menu.picker.reveal = self.menu.cursor > 0;
    }

    /// A new pick opens its repo again, even one closed by hand before.
    pub(super) fn forget_picked_fold(&mut self) {
        let Some(ProjectPick::Project(id)) = self.work_pick() else { return };
        let doc = &self.data.projects;
        let repo = doc.workspace(id).and_then(|w| doc.repo_of(w)).map_or(id, |r| &r.id).clone();
        self.projects.folds.repos.remove(&repo);
    }

    /// A pill: the popover browses `space` alone, its own row highlighted; the list behind keeps its filter.
    pub fn browse_space(&mut self, space: Option<String>) {
        self.leave_inline();
        self.menu.picker.space = space;
        self.menu.cursor = 0;
    }

    /// A pill pressed twice picks its space at once; All is no place to start in, so there it only browses.
    pub fn pick_space(&mut self, space: Option<String>, tx: &mut Tx) {
        let Some(menu) = self.open_menu_kind().filter(|m| *m != Menu::Place || space.is_some()) else { return };
        self.pick(menu, Pick::Project(space.map(ProjectPick::Space)), tx);
    }

    /// The Archived pill and ⌘⇧A: an open edit stays on its row unless the toggle takes that row away.
    pub fn toggle_archived_projects(&mut self) {
        self.menu.picker.archived ^= true;
        if self.menu.picker.inline.is_none() {
            self.menu.cursor = 0;
        }
        self.menu.picker.reveal = true;
        self.seat_inline();
    }

    pub(super) fn picker_query_changed(&mut self) {
        self.menu.picker.matches = None;
        self.menu.picker.strays = false;
        self.menu.picker.inline = None;
    }

    /// A press on a row or Return on the highlighted one: it is picked and the popover closes, or it unfolds what it counts,
    /// as Other does where one folder is wanted.
    pub fn pick_row(&mut self, row: &PickerRow, tx: &mut Tx) {
        let Some(menu) = self.open_menu_kind() else { return };
        if row.kind.only_folds() || menu == Menu::Place && row.kind == RowKind::Other {
            return self.fold_row(row);
        }
        self.pick(menu, Pick::Project(row.pick.clone()), tx);
    }

    /// The chevron, and → or ←, on a row with rows under it.
    pub fn fold_row(&mut self, row: &PickerRow) {
        let Some(open) = row.open else { return };
        let lit = self.highlighted_row();
        match (&row.kind, &row.project) {
            (RowKind::Repo, Some(id)) => drop(self.projects.folds.repos.insert(id.clone(), !open)),
            (RowKind::MoreRepos, _) => {
                if let Some(space) = &row.folds {
                    self.projects.folds.more.insert(space.clone(), !open);
                }
            }
            (RowKind::Other, _) => self.projects.folds.other = !open,
            (RowKind::Strays, _) => self.menu.picker.strays = !open,
            (RowKind::Matches, _) => self.menu.picker.matches = Some(!open),
            _ => {}
        }
        // The highlight stays on its row, or goes to the one it folded into.
        if lit.is_some_and(|lit| !self.highlight(&lit)) {
            self.highlight(row);
        }
        self.seat_inline();
    }

    /// The row the open edit is on.
    pub fn inline_row(&self, rows: &[PickerRow]) -> Option<usize> {
        let (id, _) = self.menu.picker.inline.as_ref()?;
        rows.iter().position(|row| row.project.as_ref() == Some(id))
    }

    /// Keeps the highlight on a row: the one the open edit is on, so its keys act on what is drawn; an edit whose row is
    /// gone closes.
    pub(super) fn seat_inline(&mut self) {
        if !self.picker_open() {
            return;
        }
        let rows = self.picker_rows();
        if let Some(at) = self.inline_row(&rows) {
            self.menu.picker.reveal |= at != self.menu.cursor;
            self.menu.cursor = at;
        } else {
            if self.menu.picker.inline.is_some() {
                self.leave_inline();
            }
            self.menu.cursor = self.menu.cursor.min(rows.len().saturating_sub(1));
        }
    }

    /// Has the list scroll to the row an answered edit moved, while the highlight is on it. The highlight settles first:
    /// the move and its answer can come in one refresh.
    pub(super) fn follow_moved(&mut self) {
        if let Some(moved) = self.menu.picker.moved.take() {
            self.menu.picker.reveal |= self.highlighted_row().is_some_and(|row| row.project == Some(moved));
        }
    }

    /// Scrolls to the highlight the popover opened on, `seat_inline` or the Archived toggle moved, or an answer's card
    /// opened on.
    pub(super) fn follow_inline(&mut self, tx: &mut Tx) {
        if std::mem::take(&mut self.menu.picker.reveal) {
            tx.scroll_into_view(entry_key(self.menu.cursor));
            // A card's keys go to the picker itself, never to whichever button the modal would focus first.
            let card = |i: &Inline| matches!(i, Inline::Refused { .. } | Inline::Unsafe { .. } | Inline::Working { .. });
            if self.menu.picker.inline.as_ref().is_some_and(|(_, i)| card(i)) {
                tx.focus("menu", false);
            }
        }
    }

    /// The edit open on `project`'s row.
    pub fn inline_on(&self, project: &str) -> Option<&Inline> {
        self.menu.picker.inline.as_ref().filter(|(id, _)| id == project).map(|(_, inline)| inline)
    }

    /// The ⋯'s actions for `p`: a repo's names come from GitHub, so it is only put away and brought back, and only an
    /// active workspace changes type or repo.
    pub fn project_edits(&self, p: Project<'_>) -> Vec<ProjectEdit> {
        let archived = p.archived_at_ms().is_some();
        let away = match archived {
            true => ProjectEdit::Unarchive,
            false if self.pauses(p.id()) => ProjectEdit::PauseArchive,
            false => ProjectEdit::Archive,
        };
        match p {
            Project::Workspace(w) => {
                let kind = (!archived && !self.other_kinds(p.id()).is_empty()).then_some(ProjectEdit::Kind);
                let link = if archived { Vec::new() } else { self.link_edits(w) };
                [ProjectEdit::Rename, ProjectEdit::Aliases].into_iter().chain(kind).chain(link).chain([away]).collect()
            }
            Project::Repo(_) => vec![away],
        }
    }

    /// The types of its space `workspace` is not.
    pub fn other_kinds(&self, workspace: &str) -> Vec<&WorkspaceKind> {
        let doc = &self.data.projects;
        let Some(w) = doc.workspace(workspace) else { return Vec::new() };
        doc.space(&w.space).into_iter().flat_map(|s| &s.kinds).filter(|k| k.key != w.kind).collect()
    }

    pub fn open_project_menu(&mut self, project: &str) {
        if let Some(at) = self.picker_rows().iter().position(|r| r.project.as_deref() == Some(project)) {
            self.menu.cursor = at;
        }
        self.menu.picker.reports.settle(project);
        self.menu.picker.inline = Some((project.to_owned(), Inline::Menu { cursor: 0 }));
    }

    /// Whatever is open on a row closes, and the query has the keys again.
    pub fn leave_inline(&mut self) {
        self.menu.picker.inline = None;
        self.menu.picker.field = TextEdit::default();
        self.menu.query.focused = true;
    }

    /// Takes an action of `project`'s ⋯ menu.
    pub fn take_project_edit(&mut self, project: &str, edit: ProjectEdit) {
        let named = self.data.projects.workspace(project).map(|w| w.name.clone()).unwrap_or_default();
        self.leave_inline();
        let open = |s: &mut State, inline, text: String| {
            let mut field = TextEdit::new(text);
            field.set_selection(field.text.len(), 0);
            field.focused = true;
            s.menu.query.focused = false;
            s.menu.picker.field = field;
            s.menu.picker.inline = Some((project.to_owned(), inline));
        };
        match edit {
            ProjectEdit::Rename => open(self, Inline::Rename { refused: None }, named),
            ProjectEdit::Aliases => open(self, Inline::Aliases { refused: None }, String::new()),
            ProjectEdit::Kind => self.menu.picker.inline = Some((project.to_owned(), Inline::Kinds { cursor: 0 })),
            ProjectEdit::Link | ProjectEdit::Relink => open(self, Inline::Repos { cursor: 0 }, String::new()),
            ProjectEdit::Unlink => self.set_linked_repo(project, None),
            ProjectEdit::Archive | ProjectEdit::PauseArchive => self.archive_project(project, false),
            ProjectEdit::Unarchive => self.unarchive_project(project),
        }
    }

    /// Makes `workspace` one of type `kind`; its row moves to that section.
    pub fn change_kind(&mut self, workspace: &str, kind: &str) {
        self.leave_inline();
        let workspace = workspace.to_owned();
        self.ask_project(ProjectAction::SetKind { workspace: workspace.clone(), kind: kind.to_owned() }, Asked::Kind { workspace });
    }

    /// The row the highlight is on.
    pub(super) fn highlighted_row(&self) -> Option<PickerRow> {
        if !self.picker_open() {
            return None;
        }
        self.picker_rows().into_iter().nth(self.menu.cursor)
    }

    /// Keeps the highlight on `row`, wherever the registry or a newer session put it, its repo unfolded around it if need
    /// be. Once the row is gone it goes to the first, never to the one that took its place.
    pub(super) fn follow_highlighted(&mut self, row: &PickerRow) {
        if self.highlight(row) {
            return;
        }
        let doc = &self.data.projects;
        let workspace = row.project.as_ref().and_then(|id| doc.workspace(id));
        if let Some(repo) = workspace.and_then(|w| doc.repo_of(w)).map(|r| r.id.clone()) {
            let was = self.projects.folds.repos.insert(repo.clone(), true);
            if self.highlight(row) {
                return;
            }
            // Archived, say, it has no row to unfold to.
            match was {
                Some(open) => self.projects.folds.repos.insert(repo, open),
                None => self.projects.folds.repos.remove(&repo),
            };
        }
        self.menu.cursor = 0;
    }

    /// Puts the highlight on `row`; false when it is not listed.
    fn highlight(&mut self, row: &PickerRow) -> bool {
        let Some(at) = self.picker_rows().iter().position(|r| r.is(row)) else { return false };
        self.menu.cursor = at;
        true
    }

    /// The rename field's Return: an empty or unchanged name changes nothing. The field stays until the registry took the
    /// name, so a refused one is there to edit.
    pub fn save_project_name(&mut self) {
        let Some((workspace, Inline::Rename { .. })) = self.menu.picker.inline.clone() else { return };
        let name = self.menu.picker.field.text.trim().to_owned();
        let named = || self.data.projects.workspace(&workspace).map(|w| w.name.clone());
        let asked = self.name_asked(&workspace).map(str::to_owned);
        if asked.as_ref() == Some(&name) {
            return;
        }
        let was = asked.or_else(named);
        let Some(was) = was.filter(|was| !name.is_empty() && *was != name) else { return self.leave_inline() };
        self.ask_project(
            ProjectAction::Rename { workspace: workspace.clone(), name: name.clone() },
            Asked::Rename { workspace, was, name },
        );
    }

    /// Whether `workspace`'s name stays an alias once it has another; none for one never named. Core keeps it unless
    /// another workspace of the space goes by it.
    pub fn keeps_name(&self, workspace: &str) -> Option<bool> {
        let doc = &self.data.projects;
        let w = doc.workspace(workspace).filter(|w| !w.name.is_empty())?;
        let old = w.name.to_lowercase();
        let holds = |other: &WorkspaceRecord| other.name.to_lowercase() == old || other.aliases.iter().any(|a| a.to_lowercase() == old);
        Some(!doc.workspaces.iter().any(|other| other.id != w.id && other.space == w.space && holds(other)))
    }

    /// The alias field's Return: one the workspace already has only clears the field.
    pub fn add_project_alias(&mut self) {
        let Some((workspace, Inline::Aliases { .. })) = self.menu.picker.inline.clone() else { return };
        let alias = self.menu.picker.field.text.trim().to_owned();
        let held = alias.to_lowercase();
        let has = self.data.projects.workspace(&workspace).is_none_or(|w| w.aliases.iter().any(|a| a.to_lowercase() == held));
        if alias.is_empty() || has {
            return self.menu.picker.field.clear();
        }
        self.ask_project(
            ProjectAction::AddAlias { workspace: workspace.clone(), alias: alias.clone() },
            Asked::AddAlias { workspace, alias },
        );
    }

    pub fn remove_project_alias(&mut self, workspace: &str, alias: &str) {
        self.field_edited();
        let workspace = workspace.to_owned();
        self.ask_project(
            ProjectAction::RemoveAlias { workspace: workspace.clone(), alias: alias.to_owned() },
            Asked::RemoveAlias { workspace },
        );
    }

    /// The field changed: what it said of the last name or alias no longer holds, and the first repo it finds is
    /// highlighted.
    pub fn field_edited(&mut self) {
        match &mut self.menu.picker.inline {
            Some((_, Inline::Rename { refused } | Inline::Aliases { refused })) => *refused = None,
            Some((_, Inline::Repos { cursor })) => *cursor = 0,
            _ => {}
        }
    }

    /// Why no session starts in `p`'s folder, if none does.
    pub(super) fn no_start(&self, p: Project<'_>) -> Option<NoStart> {
        match p {
            Project::Repo(r) if self.data.projects.is_kb(r) => Some(NoStart::KnowledgeBase),
            _ => p.archived_at_ms().map(|_| NoStart::Archived),
        }
    }

    /// The project that keeps sessions from starting in `p`'s folder: `p` itself, or the archived repo a workspace is put
    /// away with.
    pub(super) fn start_blocker<'a>(&'a self, p: Project<'a>) -> Option<Project<'a>> {
        let repo = || match p {
            Project::Workspace(w) => self.data.projects.repo_of(w).map(Project::Repo).filter(|r| r.archived_at_ms().is_some()),
            Project::Repo(_) => None,
        };
        self.no_start(p).map(|_| p).or_else(repo)
    }

    /// The project a new session was refused in and why, until that no longer holds or the notice goes.
    pub fn refused_start(&self) -> Option<(Project<'_>, NoStart)> {
        let p = Project::find(&self.data.projects, self.projects.refused.as_ref()?)?;
        Some((p, self.no_start(p)?))
    }

    pub(super) fn refuse_start(&mut self, project: &str) {
        self.projects.refused = Some(project.to_owned());
    }

    pub fn dismiss_refused_start(&mut self) {
        self.projects.refused = None;
    }
}

/// The key of the row at `at` with the edit open on it.
pub fn entry_key(at: usize) -> String {
    format!("project-entry-{at}")
}

/// The popover's `on_key_preview`, the ⋯ menu's too: ⌘⇧A toggles Archived; an edit in place takes its keys next; else ⇥ walks the pills, ⌘K
/// opens the highlighted row's actions, → and ← unfold and fold, and the rest is any menu's.
pub fn on_picker_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods.shift && keys::chord(ev, tx.key_base()) == Some('a') {
        s.toggle_archived_projects();
        return true;
    }
    if s.menu.picker.inline.is_some() {
        s.seat_inline();
        // A key meant for an edit that just closed does nothing to the rows.
        let Some((project, inline)) = s.menu.picker.inline.clone() else { return true };
        return on_inline_key(s, &project, inline, ev, tx) || !matches!(ev.key, Key::Escape | Key::Tab) && keys::on_preview(s, ev, tx);
    }
    let plain = !(ev.mods.cmd || ev.mods.alt || ev.mods.ctrl);
    let rows = s.picker_rows();
    let at = rows.get(s.menu.cursor);
    match &ev.key {
        Key::Tab if plain => {
            let mut spaces = vec![None];
            spaces.extend(s.data.projects.spaces.iter().map(|p| Some(p.name.clone())));
            let here = spaces.iter().position(|p| *p == s.menu.picker.space).unwrap_or_default();
            let step = if ev.mods.shift { spaces.len() - 1 } else { 1 };
            let next = spaces.swap_remove((here + step) % spaces.len());
            s.browse_space(next);
            return true;
        }
        Key::Command(c) if c.eq_ignore_ascii_case(&'k') && !ev.mods.shift => {
            if let Some(project) = at.and_then(|row| row.project.clone()) {
                s.open_project_menu(&project);
            }
            return true;
        }
        Key::Right if plain && !ev.mods.shift => {
            if let Some(row) = at.filter(|row| row.open == Some(false)) {
                s.fold_row(row);
                return true;
            }
        }
        Key::Left if plain && !ev.mods.shift => {
            // From a row under it, ← goes up to the one it folds into.
            let owner = at.filter(|row| row.child).and_then(|_| (0..s.menu.cursor).rev().find(|i| !rows[*i].child));
            if let Some(up) = owner.or_else(|| at.filter(|row| row.open == Some(true)).map(|_| s.menu.cursor)) {
                s.menu.cursor = up;
                s.fold_row(&rows[up]);
                tx.scroll_into_view(item_key(up));
                return true;
            }
        }
        _ => {}
    }
    navigate(s, ev, tx, rows.len(), item_key, |s, at, tx| {
        if let Some(row) = rows.get(at) {
            s.pick_row(row, tx);
        }
    })
}

/// An edit in place's own keys; false for one its field or the window takes.
fn on_inline_key(s: &mut State, project: &str, inline: Inline, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let plain = !(ev.mods.cmd || ev.mods.alt || ev.mods.ctrl);
    let composing = s.menu.picker.field.is_composing();
    if matches!(ev.key, Key::Escape) && plain && !composing {
        s.leave_inline();
        return true;
    }
    let set = |s: &mut State, inline| s.menu.picker.inline = Some((project.to_owned(), inline));
    match inline {
        Inline::Menu { cursor } => {
            let Some(p) = Project::find(&s.data.projects, project) else { return false };
            let edits = s.project_edits(p);
            match &ev.key {
                Key::Down if plain => set(s, Inline::Menu { cursor: (cursor + 1).min(edits.len() - 1) }),
                Key::Up if plain => set(s, Inline::Menu { cursor: cursor.saturating_sub(1) }),
                Key::Enter if plain => {
                    if let Some(edit) = edits.get(cursor) {
                        s.take_project_edit(project, *edit);
                    }
                }
                Key::Command(c) if c.eq_ignore_ascii_case(&'k') => s.leave_inline(),
                _ => return false,
            }
        }
        Inline::Kinds { cursor } => {
            let kinds: Vec<String> = s.other_kinds(project).into_iter().map(|k| k.key.clone()).collect();
            match &ev.key {
                Key::Down if plain => set(s, Inline::Kinds { cursor: (cursor + 1).min(kinds.len().saturating_sub(1)) }),
                Key::Up if plain => set(s, Inline::Kinds { cursor: cursor.saturating_sub(1) }),
                Key::Enter if plain => {
                    if let Some(kind) = kinds.get(cursor) {
                        s.change_kind(project, kind);
                    }
                }
                Key::Command(c) if c.eq_ignore_ascii_case(&'k') => s.leave_inline(),
                _ => return false,
            }
        }
        Inline::Repos { cursor } => return !composing && link::on_repos_key(s, project, cursor, ev, tx),
        Inline::Rename { .. } => match &ev.key {
            Key::Enter if plain && !composing => s.save_project_name(),
            _ => return false,
        },
        Inline::Aliases { .. } => match &ev.key {
            Key::Enter if plain && !composing => s.add_project_alias(),
            Key::Backspace if plain && s.menu.picker.field.text.is_empty() && !composing => {
                let last = s.data.projects.workspace(project).and_then(|w| w.aliases.last().cloned());
                // Held to clear what was typed, it stops there: an alias goes by a press of its own.
                if let Some(alias) = last.filter(|_| !tx.key_repeat()) {
                    s.remove_project_alias(project, &alias);
                }
            }
            _ => return false,
        },
        Inline::Refused { why: Refusal::Todos(_), force } => return s.blocked_key(project, force, ev, tx),
        Inline::Refused { why, force } => match &ev.key {
            Key::Tab | Key::Left | Key::Right if plain => set(s, Inline::Refused { why, force: !force }),
            Key::Enter if plain && force => s.archive_project(project, true),
            Key::Enter if plain => s.leave_inline(),
            _ => return false,
        },
        Inline::Unsafe { .. } | Inline::Working { .. } => match &ev.key {
            Key::Enter if plain => s.leave_inline(),
            _ => return false,
        },
    }
    true
}
