//! One window's state, and what every window shares (`Shared`: the backend, the window keys, the catalog and the
//! window registry). Backend events reach the UI thread through `setup`'s waker and `poll`'s drain.

mod bookmarks;
pub mod catalog;
pub mod editors;
pub mod find;
mod guard;
mod hooks;
pub mod hosts;
pub mod keys;
pub mod menus;
mod names;
mod overlays;
pub mod row_menu;
mod sessions;
pub mod settings;
mod shared;
pub mod sidebar;
mod windows;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use ccm_core::Command;
use ccm_domain::appearance::{self, Mode};
use ccm_domain::backend::settings::Config;
use ccm_domain::backend::{SessionActivity, Transcript};
use ccm_domain::machines::focus::escape::KeyFocus;
use ccm_domain::{Provider, SessionId, SessionRow, WindowKey};
use rune::ColorScheme;

pub use catalog::{Data, Deleted, Failure, Preview, Versions};
pub use editors::{Edit, Editor, EditorState};
pub use find::{FindState, ResultRow};
pub use guard::{Closing, Guard};
pub use hooks::{close_request, on_close, on_focus, on_quit, open_url, quit_request};
pub use hosts::OpenHost;
pub use menus::{Menu, MenuItem, MenuState, Pick};
pub use names::{display_name, resume_command, row_tokens_label, state_status, status, tokens_label};
pub use overlays::{Layer, Overlays, Surface};
pub use row_menu::{MenuAnchor, RowAction, RowMenu};
pub use settings::{FontKind, SettingsDrafts, TextSetting};
pub use shared::{Shared, WindowEvent};
pub use sidebar::{Sidebar, Tab};
pub use windows::{poll, setup};

use crate::list::filter::last_turn_ms;
use crate::list::{Filters, Sort};

/// `Event::Failed`'s `what` for Open in Zed.
pub const ZED_FAILURE: &str = "open in zed";

pub struct State {
    shared: Arc<Shared>,
    key: WindowKey,
    /// The native window's number as last announced to the backend.
    window_number: Option<u32>,
    /// The project filter seeded from Settings' default, until the list says whether that project still has sessions.
    default_unchecked: bool,
    /// When the time filter next lets a listed row go, by the backend's clock.
    relist_at: Option<i64>,
    /// The native chrome last asked for, from Settings' theme.
    scheme: Option<ColorScheme>,
    /// The shared window registry's version this window last drew.
    seen_windows: u64,
    /// The view mounted and `WindowListening` went out.
    listening: bool,
    seen: Versions,
    data: Data,
    active: Option<SessionId>,
    pub sidebar: Sidebar,
    mode: &'static Mode,
    pub filters: Filters,
    pub sort: Sort,
    /// The open menu's query, highlighted item and archived-tags toggle.
    pub menu: MenuState,
    /// The open editor's field and tag suggestions.
    pub editing: EditorState,
    /// The Find tab's query, results and popup.
    pub find: FindState,
    /// The Settings dialog's text fields.
    pub settings_drafts: SettingsDrafts,
    /// The message a bookmark or find hit opened its session at, for the transcript to scroll to.
    scroll_target: Option<(SessionId, String)>,
    /// The sessions list's multi-selection, and the row a ⇧-click picks a range from.
    selection: BTreeSet<SessionId>,
    anchor: Option<SessionId>,
    /// Each listed session's count of listed forks and copies.
    children: BTreeMap<SessionId, usize>,
    /// Sessions this window asked to delete (and the answer already in when it asked), until an answer names one of
    /// them; then that answer, until dismissed.
    pending_delete: Option<(Vec<SessionId>, Option<Arc<Deleted>>)>,
    delete_report: Option<Arc<Deleted>>,
    /// The new session this window asked for (and the one created before it), until `SessionCreated` names it.
    pending_new: Option<(Provider, String, Option<SessionId>)>,
    pub overlays: Overlays,
    /// The in-session find bar.
    find_bar: bool,
    focus: KeyFocus,
    /// `data.rows`' indices the filters admit, in list order, and a count of its changes for the virtual list.
    visible: Vec<usize>,
    list_version: u64,
    /// The latest transcript this window opened, kept current by its deltas.
    transcript: Option<(u64, Transcript)>,
    /// Why the last link this window was handed was refused, until dismissed or another session shows.
    link_refused: Option<String>,
}

impl State {
    /// The window keyed `key` (already open in `shared`), showing `session` once it mounts.
    pub fn new(shared: Arc<Shared>, key: WindowKey, session: Option<SessionId>) -> State {
        let defaults = Config::default();
        let mut state = State {
            shared,
            key,
            window_number: None,
            default_unchecked: false,
            relist_at: None,
            scheme: None,
            seen_windows: 0,
            listening: false,
            seen: Versions::default(),
            data: Data::default(),
            active: session,
            sidebar: Sidebar::new(&defaults.ui),
            mode: appearance::by_id(&defaults.appearance.default_mode),
            filters: Filters::default(),
            sort: Sort::default(),
            menu: MenuState::default(),
            editing: EditorState::default(),
            find: FindState::default(),
            settings_drafts: SettingsDrafts::default(),
            scroll_target: None,
            selection: BTreeSet::new(),
            anchor: None,
            children: BTreeMap::new(),
            pending_delete: None,
            delete_report: None,
            pending_new: None,
            overlays: Overlays::default(),
            find_bar: false,
            focus: KeyFocus::Body,
            visible: Vec::new(),
            list_version: 0,
            transcript: None,
            link_refused: None,
        };
        state.refresh();
        state
    }

    pub fn key(&self) -> &WindowKey {
        &self.key
    }

    pub fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    pub fn data(&self) -> &Data {
        &self.data
    }

    /// The settings as stored, or their defaults until they load.
    pub fn config(&self) -> &Config {
        static DEFAULTS: OnceLock<Config> = OnceLock::new();
        self.data.settings.as_deref().unwrap_or_else(|| DEFAULTS.get_or_init(Config::default))
    }

    pub fn rows(&self) -> &[SessionRow] {
        &self.data.rows
    }

    /// The rows the filters admit, in list order.
    pub fn visible(&self) -> impl Iterator<Item = &SessionRow> {
        self.visible.iter().filter_map(|&at| self.data.rows.get(at))
    }

    pub fn visible_len(&self) -> usize {
        self.visible.len()
    }

    pub fn visible_row(&self, at: usize) -> Option<&SessionRow> {
        self.data.rows.get(*self.visible.get(at)?)
    }

    pub fn list_version(&self) -> u64 {
        self.list_version
    }

    pub fn activity(&self, session: &SessionId) -> Option<&SessionActivity> {
        self.data.activity_of(session)
    }

    /// The last failed command, but Open in Zed, whose failure shows under the filters.
    pub fn load_error(&self) -> Option<&Failure> {
        self.data.failure.as_ref().filter(|f| f.what != ZED_FAILURE)
    }

    pub fn active(&self) -> Option<&SessionRow> {
        self.data.row(self.active.as_ref()?)
    }

    pub fn active_id(&self) -> Option<&SessionId> {
        self.active.as_ref()
    }

    pub fn mode(&self) -> &'static Mode {
        self.mode
    }

    /// This window's appearance mode, by its preset's id.
    pub fn set_mode(&mut self, id: &str) {
        self.mode = appearance::by_id(id);
    }

    pub fn selection(&self) -> &BTreeSet<SessionId> {
        &self.selection
    }

    pub fn transcript(&self) -> Option<&Transcript> {
        self.transcript.as_ref().map(|(_, t)| t)
    }

    /// The native chrome this window asked for.
    pub fn color_scheme(&self) -> Option<ColorScheme> {
        self.scheme
    }

    pub fn focus(&self) -> KeyFocus {
        self.focus
    }

    pub fn link_refused(&self) -> Option<&str> {
        self.link_refused.as_deref()
    }

    pub fn dismiss_link(&mut self) {
        self.link_refused = None;
    }

    /// Shows `session` in this window.
    pub fn select(&mut self, id: &SessionId) {
        self.show(Some(id.clone()));
    }

    /// What this window shows, which the backend's link router and status file follow; a refused link's notice goes.
    fn show(&mut self, session: Option<SessionId>) {
        if self.active != session {
            self.active.clone_from(&session);
            self.overlays.close_surface(&Surface::Details);
            self.scroll_target = None;
            self.link_refused = None;
            self.shared.send(Command::WindowShows { key: self.key.to_string(), session });
            self.seen_active();
        }
    }

    /// The open session is read up to its last turn, in every window.
    fn seen_active(&mut self) {
        let Some(row) = self.active.as_ref().and_then(|id| self.data.row(id)) else { return };
        let (id, at) = (row.id.clone(), last_turn_ms(row));
        if self.data.view(&id, at) {
            self.shared.viewed(&self.key, &id, at);
        }
    }

    /// Stops the backend: `on_quit` calls it in every open window, so `Backend::shutdown` is idempotent.
    pub fn shutdown(&mut self) {
        self.shared.backend().shutdown();
    }

    /// The rows the filters admit, in the sort's order; a picked row the filters hide leaves the selection. With a time
    /// filter set, the list is due again when the first listed row ages out of it.
    fn relist(&mut self) {
        let (rows, meta, now) = (&self.data.rows, &self.data.meta, self.shared.now_ms());
        let mut visible: Vec<usize> =
            rows.iter().enumerate().filter(|(_, r)| self.filters.admits(r, meta, now)).map(|(at, _)| at).collect();
        self.relist_at = self
            .filters
            .window
            .and_then(|w| visible.iter().filter_map(|&at| rows.get(at)).map(|r| last_turn_ms(r) + w.span_ms() + 1).min());
        self.sort.order(&mut visible, rows, meta);
        let shown: BTreeSet<&SessionId> = visible.iter().filter_map(|&at| rows.get(at)).map(|r| &r.id).collect();
        self.selection.retain(|id| shown.contains(id));
        self.visible = visible;
        self.list_version += 1;
    }
}
