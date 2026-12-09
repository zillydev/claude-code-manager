//! The drawn menus opened under their triggers: the project selector, the tag, time and provider filters, the
//! new-session button's CLIs and then its folders, and the session header's appearance mode. Each lists `MenuItem`s
//! for what the window holds now; ↑/↓ move the highlight, Return picks it, typing filters the searchable ones, and
//! Escape closes the menu through the resolver.

use std::collections::BTreeSet;

use ccm_domain::appearance::MODES;
use ccm_domain::backend::meta::TagDef;
use ccm_domain::{Provider, SessionRow};
use rune::{Align, FileDialogOptions, Key, KeyEvent, TextEdit, Tx};

use super::State;
use super::keys;
use super::overlays::Surface;
use super::settings::FontKind;
use crate::list::paths::{abbreviate, absolute, recent_folders};
use crate::list::projects::{self, choices, groups};
use crate::list::{ProjectPick, TimeWindow};

/// The sidebar's filter row, which its menus span.
pub const FILTER_ROW: &str = "filter-controls";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    Project,
    Tags,
    Time,
    Provider,
    /// The new-session button's ▾: which CLI to start.
    NewProvider,
    /// The folders to start a CLI's session in, once picked from the ▾.
    NewSession(Provider),
    /// This window's appearance mode, under the session header's trigger.
    Mode,
    /// Settings' pickers.
    DefaultProject,
    DefaultMode,
    Font(FontKind),
}

impl Menu {
    /// The trigger's key, which the menu anchors under.
    pub fn anchor(self) -> &'static str {
        match self {
            Menu::Project => "filter-project",
            Menu::Tags => "filter-tags",
            Menu::Time => "filter-time",
            Menu::Provider => "filter-provider",
            Menu::NewProvider | Menu::NewSession(_) => "new-session-menu",
            Menu::Mode => "header-mode",
            Menu::DefaultProject => "settings-default-project",
            Menu::DefaultMode => "settings-default-mode",
            Menu::Font(FontKind::Ui) => "settings-ui-font",
            Menu::Font(FontKind::Mono) => "settings-mono-font",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Menu::Project => "Projects",
            Menu::Tags => "Tags",
            Menu::Time => "Updated within",
            Menu::Provider => "Provider",
            Menu::NewProvider => "Start a session with",
            Menu::NewSession(Provider::Claude) => "New Claude session in",
            Menu::NewSession(Provider::Agy) => "New Agy session in",
            Menu::Mode => "Appearance mode",
            Menu::DefaultProject => "Default project",
            Menu::DefaultMode => "Default mode for new windows",
            Menu::Font(FontKind::Ui) => "UI font",
            Menu::Font(FontKind::Mono) => "Mono font",
        }
    }

    /// The menus that filter as you type, and their field's placeholder.
    pub fn search(self) -> Option<&'static str> {
        match self {
            Menu::Project | Menu::DefaultProject => Some("Filter projects"),
            Menu::Tags => Some("Filter tags"),
            Menu::NewSession(_) => Some("Filter folders, or type a path"),
            Menu::Time | Menu::Provider | Menu::NewProvider | Menu::Mode | Menu::DefaultMode | Menu::Font(_) => None,
        }
    }

    /// Which edge of its trigger the menu lines up with: the header's mode menu sits by the window's right edge, so it
    /// hangs leftward.
    pub fn align(self) -> Align {
        if self == Menu::Mode { Align::End } else { Align::Start }
    }

    /// The filter row's menus, which span the row under it as Tauri's `fullWidth` Dropdown does, so a long name never
    /// carries one past the sidebar.
    pub fn spans_row(self) -> bool {
        matches!(self, Menu::Project | Menu::Tags | Menu::Time | Menu::Provider | Menu::NewProvider | Menu::NewSession(_))
    }

    /// The menus Tauri lists in a `MenuList`, which caps the list's height before it scrolls (`max-h-64`).
    pub fn capped(self) -> bool {
        !matches!(self, Menu::NewProvider | Menu::NewSession(_) | Menu::Mode)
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
    /// The provider filter; `None` lists both CLIs.
    Provider(Option<Provider>),
    /// The CLI the new-session button starts.
    NewProvider(Provider),
    Folder(String),
    /// This window's appearance mode, by id.
    Mode(&'static str),
    /// The folder dialog.
    OtherFolder,
    /// Settings' default project; `None` starts windows unfiltered.
    DefaultProject(Option<ProjectPick>),
    DefaultMode(&'static str),
    /// A font preset's key, or `None` for a custom family.
    Font(FontKind, Option<&'static str>),
}

/// One row of an open menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub pick: Pick,
    pub label: String,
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
}

impl MenuItem {
    pub(super) fn new(pick: Pick, label: impl Into<String>, checked: bool) -> MenuItem {
        MenuItem { pick, label: label.into(), detail: None, checked, tag_color: None, section: None, divider: false, help: None }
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
}

/// What the provider filter's menu and trigger call `provider`.
pub fn provider_filter_label(provider: Option<Provider>) -> &'static str {
    match provider {
        None => "All providers",
        Some(Provider::Claude) => "Claude Code",
        Some(Provider::Agy) => "Antigravity (agy)",
    }
}

/// A CLI's short name, as the new-session button says it.
pub fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude",
        Provider::Agy => "Agy",
    }
}

/// The tag menu's header over the archived tags.
const ARCHIVED: &str = "Archived";

/// The new-session menu's headers over its recent folders and its projects.
const RECENT: &str = "Recent";
const PROJECTS: &str = "Projects";

/// The most recent folders a new-session menu offers.
const RECENT_FOLDERS: usize = 8;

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
    /// Opens `menu` in place of any other, its search field focused.
    pub fn open_menu(&mut self, menu: Menu) {
        self.open_menu_surface(Surface::Menu(menu));
        self.menu.query.focused = menu.search().is_some();
    }

    /// Opens a menu surface in place of any other, its highlight on the first item.
    pub(super) fn open_menu_surface(&mut self, surface: Surface) {
        self.close_menu();
        self.menu = MenuState::default();
        self.overlays.open(surface);
    }

    /// Closes every menu: the filters', the new-session folders and a session's actions.
    pub fn close_menu(&mut self) {
        self.overlays.close_where(Surface::is_menu);
    }

    pub fn open_menu_kind(&self) -> Option<Menu> {
        self.overlays.layers().iter().rev().find_map(|l| match l.surface {
            Surface::Menu(m) => Some(m),
            _ => None,
        })
    }

    /// The query changed: the highlight goes back to the first item.
    pub fn menu_query_changed(&mut self) {
        self.menu.cursor = 0;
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
                self.project_items(&rows, self.filters.project.as_ref(), &query, "All projects", Pick::Project)
            }
            Menu::Tags => self.tag_items(&query),
            Menu::Time => {
                let any = MenuItem::new(Pick::Window(None), "Any time", self.filters.window.is_none());
                let windows = TimeWindow::ALL.map(|w| MenuItem::new(Pick::Window(Some(w)), w.label(), self.filters.window == Some(w)));
                [any].into_iter().chain(windows).collect()
            }
            Menu::Provider => [None, Some(Provider::Claude), Some(Provider::Agy)]
                .map(|p| MenuItem::new(Pick::Provider(p), provider_filter_label(p), self.filters.provider == p))
                .into(),
            Menu::NewProvider => {
                // The ellipsis promises the folder list, which a filtered folder skips.
                let more = if self.filter_folder().is_some() { "" } else { "…" };
                [Provider::Claude, Provider::Agy]
                    .map(|p| MenuItem::new(Pick::NewProvider(p), format!("New {} session{more}", provider_name(p)), false))
                    .into()
            }
            Menu::NewSession(_) => self.folder_items(&query),
            Menu::Mode => MODES
                .iter()
                .map(|m| MenuItem::new(Pick::Mode(m.id), m.name, m.id == self.mode().id).detail(Some(m.description.to_owned())))
                .collect(),
            settings => self.settings_menu_items(settings, &query).unwrap_or_default(),
        }
    }

    /// The tag filter's items for `query`, as Tauri's `tagItems`: the picked tags pinned (archived or not, so a picked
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

    /// The new-session menu's items for `query`: a typed path to start in, the recent folders, and, while no project
    /// filter points anywhere, every project as a project selector would list it, each started in its folder; then the
    /// folder dialog.
    fn folder_items(&self, query: &str) -> Vec<MenuItem> {
        let home = self.shared.home();
        let typed = self.menu.query.text.trim();
        let path = (typed.starts_with('/') || typed.starts_with('~')).then(|| absolute(typed, home)).flatten();
        let mut items: Vec<MenuItem> =
            path.map(|p| MenuItem::new(Pick::Folder(p.clone()), format!("Start in {}", abbreviate(&p, home)), false)).into_iter().collect();
        let projects = if self.filters.project.is_none() { self.project_folders(query) } else { Vec::new() };
        let recent_section = (!projects.is_empty()).then(|| RECENT.to_owned());
        let recent = recent_folders(&self.data.rows, RECENT_FOLDERS).into_iter().map(|f| (abbreviate(&f, home), f));
        items.extend(recent.filter(|(shown, _)| query.is_empty() || shown.to_lowercase().contains(query)).map(|(shown, f)| MenuItem {
            section: recent_section.clone(),
            help: Some(f.clone()),
            ..MenuItem::new(Pick::Folder(f), shown, false)
        }));
        items.extend(projects);
        items.push(MenuItem::new(Pick::OtherFolder, "Other folder…", false));
        items
    }

    /// Every project `query` keeps (by name, or by folder once it holds `/`) under the Projects header: by its name, or
    /// by name and folder where folders share the name, the whole folder its tooltip.
    fn project_folders(&self, query: &str) -> Vec<MenuItem> {
        let home = self.shared.home();
        let all = groups(&self.data.rows);
        let split: BTreeSet<&str> = all.iter().filter(|g| g.cwds.len() > 1).map(|g| g.name.as_str()).collect();
        let mut items = Vec::new();
        for g in projects::matching(&all, query) {
            for cwd in &g.cwds {
                let label =
                    if split.contains(g.name.as_str()) { format!("{} · {}", g.name, abbreviate(cwd, home)) } else { g.name.clone() };
                let item = MenuItem::new(Pick::Folder(cwd.clone()), label, false);
                items.push(MenuItem { section: Some(PROJECTS.to_owned()), help: Some(cwd.clone()), ..item });
            }
        }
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
        choices(&offered, selected, query, none, self.shared.home())
            .into_iter()
            .map(|c| {
                let checked = c.pick.as_ref() == selected;
                MenuItem { section: c.section, divider: c.divider, help: c.folder, ..MenuItem::new(pick(c.pick), c.label, checked) }
            })
            .collect()
    }

    /// Takes `pick` from `menu`; every pick but a tag's closes it.
    pub fn pick(&mut self, menu: Menu, pick: Pick, tx: &mut Tx) {
        if !matches!(pick, Pick::Tag(_)) {
            self.close_menu();
        }
        if self.pick_setting(&pick) {
            return;
        }
        match pick {
            Pick::Project(project) => self.set_project(project),
            Pick::Tag(tag) => self.toggle_tag(&tag),
            Pick::Window(window) => self.set_window(window),
            Pick::Provider(provider) => self.set_provider(provider),
            Pick::NewProvider(provider) => self.pick_new_provider(provider),
            Pick::Mode(id) => self.set_mode(id),
            Pick::Folder(folder) => {
                if let Menu::NewSession(provider) = menu {
                    self.new_session(provider, &folder);
                }
            }
            Pick::DefaultProject(_) | Pick::DefaultMode(_) | Pick::Font(..) => {}
            Pick::OtherFolder => {
                let Menu::NewSession(provider) = menu else { return };
                let options = FileDialogOptions {
                    title: menu.label().to_owned(),
                    directory: self.shared.home().map(Into::into),
                    ..Default::default()
                };
                tx.open_folder(options, move |s: &mut State, picked, _tx| {
                    if let Ok(Some(folder)) = picked {
                        s.new_session(provider, &folder.display().to_string());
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

/// A filter or folder menu's `on_key_preview`.
pub fn on_menu_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(menu) = s.open_menu_kind() else { return keys::on_preview(s, ev, tx) };
    let items = s.menu_items(menu);
    navigate(s, ev, tx, items.len(), item_key, |s, at, tx| {
        if let Some(item) = items.into_iter().nth(at) {
            s.pick(menu, item.pick, tx);
        }
    })
}

#[cfg(test)]
mod tests;
