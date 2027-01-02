//! One window's state, and what every window shares (`Shared`: the backend, the window keys, the catalog and the
//! window registry). Backend events reach the UI thread through `setup`'s waker and `poll`'s drain.

pub mod archive;
pub mod automations;
pub mod board;
mod bookmarks;
pub mod capture;
pub mod catalog;
pub mod chat;
pub mod deletes;
mod details;
pub mod editors;
pub mod find;
pub mod find_bar;
pub mod fork;
mod guard;
mod hooks;
pub mod hosts;
pub mod keys;
mod leaving;
pub mod lightbox;
pub mod lineage;
mod listing;
pub mod menus;
mod moment;
mod names;
mod overlays;
pub mod projects;
mod reading;
pub mod rename;
pub mod row_menu;
pub mod session_list;
pub mod session_todos;
mod sessions;
pub mod settings;
mod shared;
pub mod sidebar;
mod split;
mod stats;
pub mod todos;
pub mod transcript;
pub mod turn_menu;
pub mod update;
pub mod usage;
mod windows;
pub mod workers;
pub mod zed;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use ccm_core::Command;
use ccm_domain::appearance::{self, Mode};
use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::meta::MetaCommand;
use ccm_domain::backend::settings::Config;
use ccm_domain::machines::focus::escape::KeyFocus;
use ccm_domain::{SessionId, SessionRow, WindowKey};

pub use catalog::{Data, Deleted, Failure, Preview, Versions};
pub use editors::{Edit, Editor, EditorState};
pub use find::{FindState, ResultRow};
pub use find_bar::{FindBar, Toggle};
pub use guard::{Closing, Guard};
pub use hooks::{close_request, on_close, on_focus, on_quit, on_reopen, open_url, poll, quit_request, setup};
pub use hosts::OpenHost;
pub use leaving::Leaving;
pub use lightbox::{Lightbox, LightboxLayout};
pub use menus::{Menu, MenuItem, MenuState, Pick};
pub use names::{
    TitleStatus, display_name, row_model_label, row_model_name, row_tokens_label, run_status, state_status, status, title_status,
};
pub use overlays::{Layer, Overlays, Surface};
pub use rename::Renaming;
pub use row_menu::{MenuAnchor, RowAction, RowMenu};
use sessions::PendingNew;
pub use settings::{FontKind, SettingsDrafts, TextSetting};
pub use shared::{Named, Shared, TodoCatalog, WindowEvent};
pub use sidebar::{Sidebar, Tab};
pub use split::Split;
pub use stats::ViewStats;
pub use todos::TodosState;
pub use transcript::TranscriptView;
pub use turn_menu::{TurnAction, TurnMenu};
pub use update::{Holdup, Update};
pub(crate) use windows::{poll as session_poll, setup as session_setup};

use crate::list::{Filters, Sort};

/// `Event::Failed`'s `what` for Open in Zed.
pub const ZED_FAILURE: &str = "open in zed";

pub struct State {
    shared: Arc<Shared>,
    key: WindowKey,
    /// The native window has focus: only then is what it shows being read.
    window_focused: bool,
    /// The user is reading the open session: this window has focus and shows its bottom.
    reading: bool,
    /// What the open session's daemon was last told of it.
    reported: Option<reading::Reported>,
    /// The project filter seeded from Settings' default, until the list says whether that project still has sessions.
    default_unchecked: bool,
    /// A default project on a remote this window does not know by name yet.
    default_pending: Option<String>,
    /// Filters came from an update restart, so Settings' `defaultProject` leaves them alone.
    filters_restored: bool,
    /// When the time filter next lets a listed row go, by the backend's clock.
    relist_at: Option<i64>,
    /// The shared window registry's version this window last drew.
    seen_windows: u64,
    seen: Versions,
    data: Data,
    active: Option<SessionId>,
    pub sidebar: Sidebar,
    mode: &'static Mode,
    pub filters: Filters,
    pub sort: Sort,
    /// The open menu's query, highlighted item and archived-tags toggle.
    pub menu: MenuState,
    /// The project selector's folds and asks, which outlive its popover.
    projects: projects::Projects,
    /// The open editor's field and tag suggestions.
    pub editing: EditorState,
    /// The row whose name is being edited inline.
    pub renaming: Renaming,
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
    /// This window's deletes in flight and the report of their answers.
    deletes: deletes::Deletes,
    /// The new session this window asked for, until `SessionCreated` answers it.
    pending_new: Option<PendingNew>,
    pub overlays: Overlays,
    /// Zoom and pan state for the image preview lightbox.
    pub lightbox: Lightbox,
    /// The in-session find bar.
    pub find_bar: FindBar,
    focus: KeyFocus,
    /// The rows the filters admit (`row_at`), in list order, the archived ones last while their fold is open, and a count of its changes for the virtual list.
    visible: Vec<usize>,
    /// The fold over the archived rows at the list's end, and the last archive's Undo.
    archive: archive::Archive,
    /// How many sessions the list holds with no filter on: all but the archived and the registry's hidden ones.
    listed: usize,
    list_version: u64,
    /// The open session, unread when the window came to its bottom: reading it leaves it among the unread.
    held: Option<listing::Held>,
    pub list_scroll: session_list::ListScroll,
    /// The open session's transcript: its view, turns, rows, folds and scroll.
    transcript: TranscriptView,
    /// Why the last link this window was handed was refused, until dismissed or another session shows.
    link_refused: Option<String>,
    /// A remote file sent to Zed, copied as `<machine>:<path>` should the open of its ticket fail.
    zed_fallback: Option<(String, u64)>,
    /// The session's id went to the clipboard: for a moment, its `copy` says so.
    copied: Option<moment::Moment<()>>,
    /// The forks this window asked for, and why the last one failed.
    fork: fork::Forking,
    /// Copy as image: the capture running, and for a moment how the last one went.
    capture: capture::Capture,
    /// The row whose message id went to the clipboard, for a moment.
    id_copied: Option<moment::Moment<String>>,
    /// View runs and row bodies built, which tests hold scroll paths and resizes to.
    pub view_stats: ViewStats,
    /// The chat pane's box, menus and lines in this window.
    pub chat: chat::ChatPane,
    /// How each remote machine reads, as of this window's last poll.
    links: BTreeMap<ccm_domain::MachineId, catalog::Link>,
    /// The installed update as of this window's last poll.
    update: Update,
    /// The sidebar's Usage popover.
    usage: usage::UsagePeek,
    /// Live hosted sessions to re-claim for this window once its machine's capabilities arrive.
    relaunch_hosted: Vec<ccm_domain::SessionKey>,
    /// The Automations tab and the page of it the main pane shows.
    pub automations: automations::Automations,
    /// The shown workspace's todos, in the header's popover or on the archive card.
    boards: board::Boards,
    /// Who spawned whom, what each owner's workers do, and the Workers popover.
    pub workers: workers::Workers,
}

impl State {
    /// The window keyed `key` (already open in `shared`), showing `session` once it mounts.
    pub fn new(shared: Arc<Shared>, key: WindowKey, session: Option<SessionId>) -> State {
        Self::new_restored(shared, key, session, None, None, Vec::new())
    }

    /// Hosted sessions wait for the daemon to announce its capabilities.
    pub(crate) fn new_restored(
        shared: Arc<Shared>,
        key: WindowKey,
        session: Option<SessionId>,
        sidebar: Option<crate::update::RelaunchSidebar>,
        restored_filters: Option<crate::update::RelaunchFilters>,
        relaunch_hosted: Vec<ccm_domain::SessionKey>,
    ) -> State {
        let defaults = Config::default();
        let sidebar = match sidebar {
            Some(restored) => Sidebar::restored(restored),
            None => Sidebar::new(&defaults.ui),
        };
        let filters_restored = restored_filters.is_some();
        let (filters, sort) = match restored_filters {
            Some(restored) => {
                let filters = Filters {
                    text: rune::TextEdit::new(restored.text),
                    project: restored.project,
                    provider: restored.provider,
                    machine: restored.machine,
                    tags: restored.tags,
                    window: restored.window,
                };
                (filters, restored.sort)
            }
            None => (Filters::default(), Sort::default()),
        };
        if !relaunch_hosted.is_empty() {
            shared.remember_homes(&key, &relaunch_hosted);
        }
        let mut state = State {
            shared,
            key,
            window_focused: false,
            reading: false,
            reported: None,
            default_unchecked: false,
            default_pending: None,
            filters_restored,
            relist_at: None,
            seen_windows: 0,
            seen: Versions::default(),
            data: Data::default(),
            active: session,
            sidebar,
            mode: appearance::by_id(&defaults.appearance.default_mode),
            filters,
            sort,
            menu: MenuState::default(),
            projects: projects::Projects::default(),
            editing: EditorState::default(),
            renaming: Renaming::default(),
            find: FindState::default(),
            settings_drafts: SettingsDrafts::default(),
            scroll_target: None,
            selection: BTreeSet::new(),
            anchor: None,
            children: BTreeMap::new(),
            deletes: deletes::Deletes::default(),
            pending_new: None,
            overlays: Overlays::default(),
            lightbox: Lightbox::default(),
            find_bar: FindBar::default(),
            focus: KeyFocus::Body,
            visible: Vec::new(),
            archive: archive::Archive::default(),
            listed: 0,
            list_version: 0,
            held: None,
            list_scroll: session_list::ListScroll::default(),
            transcript: TranscriptView::default(),
            link_refused: None,
            zed_fallback: None,
            copied: None,
            fork: fork::Forking::default(),
            capture: capture::Capture::default(),
            id_copied: None,
            view_stats: ViewStats::default(),
            chat: chat::ChatPane::default(),
            links: BTreeMap::new(),
            update: Update::default(),

            usage: usage::UsagePeek::default(),
            relaunch_hosted,
            workers: workers::Workers::default(),
            boards: board::Boards::default(),
            automations: automations::Automations::default(),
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

    /// The rows the list shows, in its order: an open fold's archived ones last.
    pub fn visible(&self) -> impl Iterator<Item = &SessionRow> {
        self.visible.iter().filter_map(|&at| self.row_at(at))
    }

    /// How many sessions there are to show with no filter on.
    pub fn listed_len(&self) -> usize {
        self.listed
    }

    /// How many rows the filters admit, the archived ones aside.
    pub fn visible_len(&self) -> usize {
        self.archive.active
    }

    pub fn visible_row(&self, at: usize) -> Option<&SessionRow> {
        self.row_at(*self.visible.get(at)?)
    }

    pub fn list_version(&self) -> u64 {
        self.list_version
    }

    pub fn activity(&self, session: &SessionId) -> Option<&SessionActivity> {
        self.data.activity_of(session)
    }

    /// The last failed command, but Open in Zed's (`zed_error`) and an archive's (`archive_error`).
    pub fn load_error(&self) -> Option<&Failure> {
        self.data.failure.as_ref()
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

    /// The shown session's appearance mode, by its preset's id: the reader's folds go, as the mode sets every part
    /// afresh. It is saved as the session's own, but for Settings' default, which the session then follows.
    pub fn set_mode(&mut self, id: &str) {
        let mode = appearance::by_id(id);
        if let Some(session) = self.active.clone() {
            let own = (mode.id != self.default_mode().id).then(|| mode.id.to_owned());
            if own.as_deref() != self.saved_mode(&session) {
                self.edit_meta(MetaCommand::SetMode { session, mode: own });
            }
        }
        if self.adopt_mode(mode.id) {
            self.rebuild_rows();
        }
    }

    /// Settings' `default_mode`, which a session with no mode of its own shows in.
    fn default_mode(&self) -> &'static Mode {
        appearance::by_id(&self.config().appearance.default_mode)
    }

    /// The mode id `session` saved as its own, if any.
    fn saved_mode(&self, session: &SessionId) -> Option<&str> {
        self.data.meta.sessions.get(session.as_str())?.mode.as_deref()
    }

    /// Takes the shown session's mode: its own, or Settings' default. Whether it changed, so the caller rebuilds rows.
    fn follow_mode(&mut self) -> bool {
        let saved = self.active.as_ref().and_then(|id| self.saved_mode(id)).map(appearance::by_id);
        self.adopt_mode(saved.unwrap_or_else(|| self.default_mode()).id)
    }

    /// Takes mode `id`, resetting the transcript's folds when it changes; the caller rebuilds the rows.
    fn adopt_mode(&mut self, id: &str) -> bool {
        let mode = appearance::by_id(id);
        let changed = mode.id != self.mode.id;
        if changed {
            self.mode = mode;
            self.transcript.mode_changed();
        }
        changed
    }

    pub fn selection(&self) -> &BTreeSet<SessionId> {
        &self.selection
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
        // A new session answered late, as after a lost connection, never takes the window from what was opened since.
        self.pending_new = None;
        self.show(Some(id.clone()));
    }

    /// What this window shows, which the backend's link router and status file follow; a refused link's notice goes.
    fn show(&mut self, session: Option<SessionId>) {
        if session.is_some() {
            self.leave_page();
        }
        if self.active != session {
            self.stop_reading();
            self.owe_reveal(session.clone());
            let was = std::mem::replace(&mut self.active, session.clone());
            let of_session =
                |s: &Surface| matches!(s, Surface::Details | Surface::Workers | Surface::Todos | Surface::Menu(Menu::Zed | Menu::Place));
            self.overlays.close_where(of_session);
            self.scroll_target = None;
            self.link_refused = None;
            self.shut_find();
            self.shared.send(Command::WindowShows { key: self.key.to_string(), session });
            self.reported = None;
            self.open_transcript();
            if self.follow_mode() {
                self.rebuild_rows();
            }
            self.chat_shown(was);
            self.held = None;
            self.recount_todos();
            self.follow_reading();
            self.regroup();
        }
    }
}
