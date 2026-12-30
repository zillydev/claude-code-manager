//! The drawn menus opened under their triggers: the project selector, the tag, time and provider filters, the
//! folders "+ New" offers, and the session header's appearance mode and Open in Zed. Each lists `MenuItem`s
//! for what the window holds now; ↑/↓ move the highlight, Return picks it, typing filters the searchable ones, and
//! Escape closes the menu through the resolver.

use std::collections::BTreeSet;

use ccm_domain::appearance::MODES;
use ccm_domain::backend::meta::TagDef;
use ccm_domain::{MachineId, Provider, SessionRow};

use crate::list::projects::Folder;
use rune::{Align, FileDialogOptions, Key, KeyEvent, TextEdit, Tx};

use super::State;
use super::catalog::THIS_MAC;
use super::chat::lazy::LazyTarget;
use super::keys;
use super::overlays::Surface;
use super::projects::{Picker, ProjectEdit};
use super::settings::FontKind;
use super::sidebar::Tab;
use crate::list::automations::RunFilter;
use crate::list::projects::{self, choices, groups};
use crate::list::registry::ALL_SPACES;
use crate::list::{ProjectPick, TimeWindow};
use crate::tokens::glyphs::Status;

/// The sidebar's filter row, which its menus span.
pub const FILTER_ROW: &str = "filter-controls";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    /// The work selector, over the sidebar's filter.
    Project,
    /// The same selector in a start screen's title: a pick moves the screen there and leaves the filter alone.
    Place,
    Tags,
    Time,
    Provider,
    /// The machine filter, while a remote is configured.
    Machine,
    /// The folders "+ New" offers to start a session in.
    NewSession,
    /// The spaces and repos the Automations tab's "+ New" can start in.
    NewAutomation,
    /// The shown automation's actions, under its ⋯.
    AutomationMore,
    /// The repos the shown automation can be listed under.
    AutomationRepo,
    /// Which of the shown automation's runs are listed.
    Runs,
    /// A remote machine's folders, from "+ New": the query is a path on it (`MenuState::browsing`).
    Browse,
    /// The shown session's appearance mode, under the session header's trigger.
    Mode,
    /// The open session's workspace and its worktrees, under the header's Open in Zed.
    Zed,
    /// The type a new workspace's start screen makes, under its chip.
    Kind,
    /// Settings' pickers.
    DefaultProject,
    DefaultProvider,
    DefaultMode,
    Font(FontKind),
}

impl Menu {
    /// The trigger's key, which the menu anchors under.
    pub fn anchor(self) -> &'static str {
        match self {
            Menu::Project => "filter-project",
            Menu::Place => "start-place",
            Menu::Tags => "filter-tags",
            Menu::Time => "filter-time",
            Menu::Provider => "filter-provider",
            Menu::Machine => "filter-machine",
            Menu::NewSession | Menu::Browse => "new-session",
            Menu::NewAutomation => "new-automation",
            Menu::AutomationMore | Menu::AutomationRepo => "automation-more",
            Menu::Runs => "run-filter",
            Menu::Mode => "header-mode",
            Menu::Zed => "header-zed-menu",
            Menu::Kind => "start-kind",
            Menu::DefaultProject => "settings-default-project",
            Menu::DefaultProvider => "settings-default-provider",
            Menu::DefaultMode => "settings-default-mode",
            Menu::Font(FontKind::Ui) => "settings-ui-font",
            Menu::Font(FontKind::Mono) => "settings-mono-font",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Menu::Project | Menu::Place => "Work",
            Menu::Tags => "Tags",
            Menu::Time => "Updated within",
            Menu::Provider => "Provider",
            Menu::Machine => "Machine",
            Menu::NewSession => "New session in",
            Menu::Browse => "Browse a remote machine",
            Menu::NewAutomation => "New automation in",
            Menu::AutomationMore => "Automation actions",
            Menu::AutomationRepo => "Link to repo",
            Menu::Runs => "Runs",
            Menu::Mode => "Appearance mode",
            Menu::Zed => "Open in Zed",
            Menu::Kind => "Workspace type",
            Menu::DefaultProject => "Default work",
            Menu::DefaultProvider => "Default provider",
            Menu::DefaultMode => "Default appearance mode",
            Menu::Font(FontKind::Ui) => "UI font",
            Menu::Font(FontKind::Mono) => "Mono font",
        }
    }

    /// The menus that filter as you type, and their field's placeholder.
    pub fn search(self) -> Option<&'static str> {
        match self {
            Menu::Project | Menu::Place | Menu::DefaultProject => Some("Filter work"),
            Menu::Tags => Some("Filter tags"),
            Menu::NewSession => Some("Filter folders, or type a path"),
            Menu::NewAutomation => Some("Search spaces and repos…"),
            Menu::AutomationRepo => Some("Find a repo…"),
            Menu::Browse => Some("A folder, or ~/path"),
            Menu::Time
            | Menu::Provider
            | Menu::Machine
            | Menu::AutomationMore
            | Menu::Runs
            | Menu::Mode
            | Menu::Zed
            | Menu::Kind
            | Menu::DefaultProvider
            | Menu::DefaultMode
            | Menu::Font(_) => None,
        }
    }

    /// Which edge of its trigger the menu lines up with: the main pane's menus sit by the window's right edge, so they
    /// hang leftward.
    pub fn align(self) -> Align {
        let right = matches!(self, Menu::Mode | Menu::Zed | Menu::AutomationMore | Menu::AutomationRepo | Menu::Runs);
        if right { Align::End } else { Align::Start }
    }

    /// The filter row's menus, which span the row under it, so a long name never
    /// carries one past the sidebar.
    pub fn spans_row(self) -> bool {
        matches!(
            self,
            Menu::Project
                | Menu::Tags
                | Menu::Time
                | Menu::Provider
                | Menu::Machine
                | Menu::NewSession
                | Menu::NewAutomation
                | Menu::Browse
        )
    }

    /// The menus whose list stops growing at `ems::MENU_LIST` (`max-h-64`) and scrolls past it.
    pub fn capped(self) -> bool {
        !matches!(self, Menu::NewSession | Menu::Mode)
    }
}

/// What an item does when picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// The project filter; `None` lists every project.
    Project(Option<ProjectPick>),
    /// Adds the tag to the filter or takes it out; the menu stays open.
    Tag(String),
    Window(Option<TimeWindow>),
    /// The provider filter; `None` lists every CLI.
    Provider(Option<Provider>),
    /// The machine filter; `None` lists every machine.
    Machine(Option<MachineId>),
    /// Start a new session in a folder on its machine.
    Folder(Folder),
    /// A start screen whose first send makes its workspace.
    Lazy(LazyTarget),
    /// The type the shown start screen makes, by its key.
    Kind(String),
    /// An action on the shown automation's workspace.
    Automation(ProjectEdit),
    /// The repo to list the shown automation under.
    LinkRepo(String),
    /// The shown automation's workspace in Zed.
    AutomationZed,
    /// The open session's workspace in Zed.
    ZedWorkspace(Folder),
    /// One of its worktrees in Zed.
    ZedWorktree(Folder),
    Runs(RunFilter),
    /// Browse a remote machine's folders in place of the menu.
    Browse(MachineId),
    /// A remote folder to go into, its path absolute.
    Enter(String),
    /// A line that only says something (a listing on its way, why it failed).
    Note,
    /// The shown session's appearance mode, by id.
    Mode(&'static str),
    /// The folder dialog.
    OtherFolder,
    /// Settings' default project; `None` starts windows unfiltered.
    DefaultProject(Option<ProjectPick>),
    /// Settings' default provider; `None` lists every provider.
    DefaultProvider(Option<Provider>),
    DefaultMode(&'static str),
    /// A font preset's key, or `None` for a custom family.
    Font(FontKind, Option<&'static str>),
}

/// One row of an open menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub pick: Pick,
    pub label: String,
    /// What places the label, muted before it.
    pub prefix: Option<String>,
    /// The label names an untitled workspace.
    pub untitled: bool,
    pub status: Option<Status>,
    pub detail: Option<String>,
    pub checked: bool,
    /// A tag's stored colour.
    pub tag_color: Option<String>,
    /// The header over the run of rows sharing it.
    pub section: Option<String>,
    /// A rule above, under the pinned pick.
    pub divider: bool,
    /// The row's tooltip.
    pub help: Option<String>,
    /// An offline machine's row is shown but neither pressed nor reached by the keys.
    pub enabled: bool,
}

impl MenuItem {
    pub(super) fn new(pick: Pick, label: impl Into<String>, checked: bool) -> MenuItem {
        MenuItem {
            pick,
            label: label.into(),
            prefix: None,
            untitled: false,
            status: None,
            detail: None,
            checked,
            tag_color: None,
            section: None,
            divider: false,
            help: None,
            enabled: true,
        }
    }

    pub(super) fn enabled(self, enabled: bool) -> MenuItem {
        MenuItem { enabled, ..self }
    }

    pub(super) fn detail(self, detail: Option<String>) -> MenuItem {
        MenuItem { detail, ..self }
    }
}

/// The open menu's query, its highlighted item, and whether the tag menu offers archived tags.
#[derive(Clone, Debug, Default)]
pub struct MenuState {
    pub query: TextEdit,
    pub cursor: usize,
    pub show_archived: bool,
    /// The project selector's popover over a registry.
    pub picker: Picker,
    /// The remote `Menu::Browse` lists folders of, and the folders already asked of it.
    pub browsing: Option<MachineId>,
    pub asked: BTreeSet<(MachineId, String)>,
}

/// What the provider filter's menu and trigger call `provider`.
pub fn provider_filter_label(provider: Option<Provider>) -> &'static str {
    match provider {
        None => "All providers",
        Some(Provider::Claude) => "Claude Code",
        Some(Provider::Agy) => "Antigravity (agy)",
        Some(Provider::Codex) => "Codex",
        Some(Provider::OpenCode) => "OpenCode",
    }
}

/// The provider filter's items: All providers, then each CLI in `Provider::ALL`'s order.
pub(super) fn provider_items(selected: Option<Provider>, pick: fn(Option<Provider>) -> Pick) -> Vec<MenuItem> {
    std::iter::once(None).chain(Provider::ALL.map(Some)).map(|p| MenuItem::new(pick(p), provider_filter_label(p), selected == p)).collect()
}

/// The tag menu's header over the archived tags.
const ARCHIVED: &str = "Archived";

/// The new-session menu's headers over its recent folders and its projects.
pub(super) const RECENT: &str = "Recent";
pub(super) const PROJECTS: &str = "Folders";

/// The most recent folders a new-session menu offers.
pub(super) const RECENT_FOLDERS: usize = 8;

/// An item row's key.
pub fn item_key(at: usize) -> String {
    format!("menu-item-{at}")
}

/// The header drawn above `items[at]`: a section heads the first of its rows.
pub fn header_at(items: &[MenuItem], at: usize) -> Option<&str> {
    let section = items[at].section.as_deref()?;
    (at == 0 || items[at - 1].section.as_deref() != Some(section)).then_some(section)
}

/// Whether a rule goes above `items[at]`: the pinned pick's divider, or the first row past a section, where no header
/// of its own draws one (a section running to the end needs none).
pub fn rule_at(items: &[MenuItem], at: usize) -> bool {
    let leaves = at > 0 && items[at - 1].section.as_ref().is_some_and(|s| items[at].section.as_ref() != Some(s));
    header_at(items, at).is_none() && (items[at].divider || leaves)
}

impl State {
    /// What the filter says while it lists everything: a Mac with no registry has folders and no spaces.
    pub fn all_work(&self) -> &'static str {
        if self.has_registry() { ALL_SPACES } else { "All folders" }
    }

    /// Opens `menu` in place of any other, its search field focused.
    pub fn open_menu(&mut self, menu: Menu) {
        self.open_menu_surface(Surface::Menu(menu));
        self.menu.query.focused = menu.search().is_some();
        if self.picker_open() {
            self.picker_opened();
        }
        if menu == Menu::Kind {
            self.menu.cursor = self.kind_items().iter().position(|i| i.checked).unwrap_or_default();
        }
    }

    /// ⌘P: closes the project selector, or opens it on the Sessions tab, or the Automations tab in front, its query focused. Under a dialog or the keys
    /// sheet, which own the keyboard, it does nothing.
    pub(super) fn toggle_project_picker(&mut self) -> bool {
        if self.chat.keys_open || self.overlays.layers().iter().any(|l| !l.surface.is_menu()) {
            return false;
        }
        if self.open_menu_kind() == Some(Menu::Project) {
            self.close_menu();
        } else {
            if !self.on_automations() || self.sidebar.collapsed {
                self.show_tab(if self.on_automations() { Tab::Automations } else { Tab::Sessions });
            }
            self.close_usage();
            self.close_dock_menus();
            self.open_menu(Menu::Project);
        }
        true
    }

    /// Opens a menu surface in place of any other, its highlight on the first item.
    pub(super) fn open_menu_surface(&mut self, surface: Surface) {
        self.close_menu();
        self.menu = MenuState::default();
        self.overlays.open(surface);
    }

    /// Closes every menu: the filters', the new-session folders and a session's actions. An edit in the project selector
    /// goes with it, so what refuses it later is said in a notice.
    pub fn close_menu(&mut self) {
        self.menu.picker.inline = None;
        self.overlays.close_where(Surface::is_menu);
    }

    pub fn open_menu_kind(&self) -> Option<Menu> {
        self.overlays.layers().iter().rev().find_map(|l| match l.surface {
            Surface::Menu(m) => Some(m),
            _ => None,
        })
    }

    /// The query changed: the highlight goes back to the first item, and a browsed folder not yet listed is asked for.
    pub fn menu_query_changed(&mut self) {
        self.menu.cursor = 0;
        self.picker_query_changed();
        self.want_listing();
    }

    pub fn toggle_archived_tags(&mut self) {
        self.menu.show_archived = !self.menu.show_archived;
        self.menu.cursor = 0;
    }

    /// What `menu` lists now, picked ones first.
    pub fn menu_items(&self, menu: Menu) -> Vec<MenuItem> {
        let query = self.menu.query.text.trim().to_lowercase();
        match menu {
            Menu::Project => {
                // While the provider filter narrows, only its projects are offered, beside the one already picked.
                let provider = self.filters.provider;
                let rows: Vec<SessionRow> = self.data.rows.iter().filter(|r| provider.is_none_or(|p| p == r.provider)).cloned().collect();
                self.project_items(&rows, self.filters.project.as_ref(), &query, self.all_work(), Pick::Project)
            }
            Menu::Place => {
                let picked = self.start_pick();
                let items = self.project_items(&self.data.rows, picked.as_ref(), &query, self.all_work(), Pick::Project);
                items.into_iter().filter(|i| i.pick != Pick::Project(None)).collect()
            }
            Menu::Tags => self.tag_items(&query),
            Menu::Time => {
                let any = MenuItem::new(Pick::Window(None), "Any time", self.filters.window.is_none());
                let windows = TimeWindow::ALL.map(|w| MenuItem::new(Pick::Window(Some(w)), w.label(), self.filters.window == Some(w)));
                [any].into_iter().chain(windows).collect()
            }
            Menu::Provider => provider_items(self.filters.provider, Pick::Provider),
            Menu::Machine => self.machine_items(),
            Menu::NewSession if self.has_registry() => self.new_items(&query),
            Menu::NewSession => self.folder_items(&query),
            Menu::Browse => self.browse_items(),
            Menu::Mode => MODES
                .iter()
                .map(|m| MenuItem::new(Pick::Mode(m.id), m.name, m.id == self.mode().id).detail(Some(m.description.to_owned())))
                .collect(),
            Menu::Zed => self.zed_items(),
            Menu::NewAutomation => self.new_automation_items(&query),
            Menu::AutomationMore => self.automation_items(),
            Menu::AutomationRepo => self.automation_repo_items(&query),
            Menu::Runs => {
                let on = self.automations.filter;
                RunFilter::ALL.iter().map(|f| MenuItem::new(Pick::Runs(*f), f.label(), *f == on)).collect()
            }
            Menu::Kind => self.kind_items(),
            settings => self.settings_menu_items(settings, &query).unwrap_or_default(),
        }
    }

    /// The machine filter's items: every machine, This Mac, then each remote, an offline one saying so.
    fn machine_items(&self) -> Vec<MenuItem> {
        let on = self.filters.machine.as_ref();
        let all = MenuItem::new(Pick::Machine(None), "All machines", on.is_none());
        let here = MenuItem::new(Pick::Machine(Some(MachineId::Local)), THIS_MAC, on == Some(&MachineId::Local));
        let remotes = self.data.remotes().filter_map(|m| {
            let id = m.id.clone()?;
            let offline = self.offline(&id).then(|| "offline".to_owned());
            Some(MenuItem::new(Pick::Machine(Some(id.clone())), m.label.clone(), on == Some(&id)).detail(offline))
        });
        [all, here].into_iter().chain(remotes).collect()
    }

    /// The tag filter's items for `query`: the picked tags pinned (archived or not, so a picked
    /// archived one stays reachable), a rule, the active tags, then the archived ones under their own header while shown.
    fn tag_items(&self, query: &str) -> Vec<MenuItem> {
        let on = &self.filters.tags;
        let matching = self.data.meta.tags.iter().filter(|t| query.is_empty() || t.name.to_lowercase().contains(query));
        let item = |t: &TagDef| MenuItem {
            tag_color: Some(t.color.clone()),
            ..MenuItem::new(Pick::Tag(t.name.clone()), t.name.clone(), on.contains(&t.name))
        };
        let (picked, rest): (Vec<&TagDef>, Vec<&TagDef>) = matching.partition(|t| on.contains(&t.name));
        // No header says so up here, so a pinned archived tag says it itself.
        let mut items: Vec<MenuItem> = picked.iter().map(|t| item(t).detail(t.archived.then(|| "archived".to_owned()))).collect();
        let pinned = items.len();
        items.extend(rest.iter().filter(|t| !t.archived).map(|t| item(t)));
        if let Some(first) = items.get_mut(pinned).filter(|_| pinned > 0) {
            first.divider = true;
        }
        let archived = rest.iter().filter(|t| t.archived && self.menu.show_archived);
        items.extend(archived.map(|t| MenuItem { section: Some(ARCHIVED.to_owned()), ..item(t) }));
        items
    }

    /// The project selector's items for `query` over `rows`' projects: `none` (unless filtered out by typing) and every
    /// project, the selected one pinned on top even when `rows` lack it.
    pub(super) fn project_items(
        &self,
        rows: &[SessionRow],
        selected: Option<&ProjectPick>,
        query: &str,
        none: &str,
        pick: impl Fn(Option<ProjectPick>) -> Pick,
    ) -> Vec<MenuItem> {
        let offered = projects::offered(&groups(&self.data.rows), groups(rows), selected);
        choices(&offered, selected, query, none, &self.data.places())
            .into_iter()
            .map(|c| {
                let checked = c.pick.as_ref() == selected;
                let item = MenuItem::new(pick(c.pick), c.label, checked).detail(c.detail);
                MenuItem { section: c.section, divider: c.divider, help: c.folder, ..item }
            })
            .collect()
    }

    /// Takes `pick` from `menu`; every pick but a tag's, a browse step's or a note closes it.
    pub fn pick(&mut self, menu: Menu, pick: Pick, tx: &mut Tx) {
        match pick {
            Pick::Browse(machine) => return self.browse(machine),
            Pick::Enter(path) => return self.enter_folder(&path),
            Pick::Note => return,
            _ => {}
        }
        if !matches!(pick, Pick::Tag(_)) {
            self.close_menu();
        }
        if self.pick_setting(&pick) {
            return;
        }
        match pick {
            Pick::Project(project) if menu == Menu::Place => {
                if let Some(place) = project {
                    self.move_start_to(&place);
                }
            }
            Pick::Project(project) => self.set_project(project),
            Pick::Tag(tag) => self.toggle_tag(&tag),
            Pick::Window(window) => self.set_window(window),
            Pick::Provider(provider) => self.set_provider(provider),
            Pick::Machine(machine) => self.set_machine(machine),
            Pick::Mode(id) => self.set_mode(id),
            Pick::Lazy(target) => self.open_lazy(target),
            Pick::Automation(edit) => self.take_automation_edit(edit),
            Pick::AutomationZed => self.open_automation_in_zed(),
            Pick::ZedWorkspace(folder) | Pick::ZedWorktree(folder) => self.open_in_zed(&folder),
            Pick::LinkRepo(repo) => {
                if let Some(id) = self.automation_page().map(|p| p.automation().to_owned()) {
                    self.set_linked_repo(&id, Some(&repo));
                }
            }
            Pick::Runs(filter) => self.automations.filter = filter,
            Pick::Kind(kind) => {
                self.set_lazy_kind(&kind);
                self.chat.draft.focused = true;
            }
            Pick::Folder(folder) => {
                if matches!(menu, Menu::NewSession | Menu::Browse) {
                    self.new_session_on(&folder.machine, &folder.path);
                }
            }
            Pick::DefaultProject(_)
            | Pick::DefaultProvider(_)
            | Pick::DefaultMode(_)
            | Pick::Font(..)
            | Pick::Browse(_)
            | Pick::Enter(_)
            | Pick::Note => {}
            Pick::OtherFolder => {
                if menu != Menu::NewSession {
                    return;
                }
                let options = FileDialogOptions {
                    title: menu.label().to_owned(),
                    directory: self.shared.home().map(Into::into),
                    ..Default::default()
                };
                tx.open_folder(options, move |shell: &mut crate::WindowShell, picked, _tx| {
                    let s = shell.session_mut();
                    if let Ok(Some(folder)) = picked {
                        s.new_session(&folder.display().to_string());
                    }
                });
            }
        }
    }
}

/// A menu's keys over its `len` items: ↑/↓ move the highlight and keep it in view (`key` names an item's element),
/// Return calls `take` with the highlighted one, and every other key goes to the window's keymap.
pub(super) fn navigate(
    s: &mut State,
    ev: &KeyEvent,
    tx: &mut Tx,
    len: usize,
    key: impl Fn(usize) -> String,
    take: impl FnOnce(&mut State, usize, &mut Tx),
) -> bool {
    let bare = !(ev.mods.cmd || ev.mods.alt || ev.mods.ctrl || ev.mods.shift);
    match &ev.key {
        Key::Down | Key::Up if bare => {
            let by = if matches!(ev.key, Key::Down) { 1 } else { -1 };
            s.menu.cursor = s.menu.cursor.saturating_add_signed(by).min(len.saturating_sub(1));
            tx.scroll_into_view(key(s.menu.cursor));
            true
        }
        Key::Enter if bare => {
            if s.menu.cursor < len {
                take(s, s.menu.cursor, tx);
            }
            true
        }
        _ => keys::on_preview(s, ev, tx),
    }
}

/// A filter or folder menu's `on_key_preview`: the highlight steps over rows that cannot be picked.
pub fn on_menu_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(menu) = s.open_menu_kind() else { return keys::on_preview(s, ev, tx) };
    if menu == Menu::Browse && browse::on_key(s, ev, tx) {
        return true;
    }
    let items = s.menu_items(menu);
    let was = s.menu.cursor;
    let took = navigate(s, ev, tx, items.len(), item_key, |s, at, tx| {
        if let Some(item) = items.get(at).filter(|i| i.enabled) {
            s.pick(menu, item.pick.clone(), tx);
        }
    });
    if s.menu.cursor != was && items.get(s.menu.cursor).is_some_and(|i| !i.enabled) {
        let down = s.menu.cursor > was;
        let next = |at: &usize| items.get(*at).is_some_and(|i| i.enabled);
        let found = if down { (s.menu.cursor..items.len()).find(next) } else { (0..s.menu.cursor).rev().find(next) };
        s.menu.cursor = found.unwrap_or(was);
        tx.scroll_into_view(item_key(s.menu.cursor));
    }
    took
}

mod automations;
mod browse;
mod folders;
#[cfg(test)]
mod tests;
mod workspaces;
