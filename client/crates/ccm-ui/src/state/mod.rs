//! One window's state, and what every window shares (`Shared`: the backend, the window keys, the catalog and the
//! window registry). Backend events reach the UI thread through `setup`'s waker and `poll`'s drain.

mod bookmarks;
pub mod capture;
pub mod catalog;
pub mod chat;
mod deletes;
mod details;
pub mod editors;
pub mod find;
pub mod find_bar;
pub mod fork;
mod guard;
mod hooks;
pub mod hosts;
pub mod keys;
pub mod lightbox;
pub mod lineage;
pub mod menus;
mod moment;
mod names;
mod overlays;
pub mod projects;
pub mod rename;
pub mod row_menu;
pub mod session_list;
mod sessions;
pub mod settings;
mod shared;
pub mod sidebar;
mod stats;
pub mod transcript;
pub mod turn_menu;
pub mod update;
pub mod usage;
mod windows;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use ccm_core::Command;
use ccm_domain::appearance::{self, Mode};
use ccm_domain::backend::SessionActivity;
use ccm_domain::backend::meta::MetaCommand;
use ccm_domain::backend::projects::Place;
use ccm_domain::backend::settings::Config;
use ccm_domain::machines::focus::escape::KeyFocus;
use ccm_domain::{SessionId, SessionRow, WindowKey};
use rune::ColorScheme;

pub use catalog::{Data, Deleted, Failure, Preview, Versions};
pub use editors::{Edit, Editor, EditorState};
pub use find::{FindState, ResultRow};
pub use find_bar::{FindBar, Toggle};
pub use guard::{Closing, Guard};
pub use hooks::{close_request, new_window, on_close, on_focus, on_quit, open_url, quit_request};
pub use hosts::OpenHost;
pub use lightbox::{Lightbox, LightboxLayout};
pub use menus::{Menu, MenuItem, MenuState, Pick};
pub use names::{TitleStatus, display_name, row_model_label, row_tokens_label, state_status, status, title_status};
pub use overlays::{Layer, Overlays, Surface};
pub use rename::Renaming;
pub use row_menu::{MenuAnchor, RowAction, RowMenu};
pub use settings::{FontKind, SettingsDrafts, TextSetting};
pub use shared::{Shared, WindowEvent};
pub use sidebar::{Sidebar, Tab};
pub use stats::ViewStats;
pub use transcript::TranscriptView;
pub use turn_menu::{TurnAction, TurnMenu};
pub use update::{Holdup, Update};
pub use windows::{poll, setup};

use crate::list::filter::last_turn_ms;
use crate::list::tier::{self, Tier};
use crate::list::{Filters, Sort};
use crate::tokens::glyphs::Status;

/// `Event::Failed`'s `what` for Open in Zed.
pub const ZED_FAILURE: &str = "open in zed";

pub struct State {
    shared: Arc<Shared>,
    key: WindowKey,
    /// The native window's number as last announced to the backend.
    window_number: Option<u32>,
    /// The native window has focus: only then is what it shows being read.
    window_focused: bool,
    /// The project filter seeded from Settings' default, until the list says whether that project still has sessions.
    default_unchecked: bool,
    /// A default project on a remote this window does not know by name yet.
    default_pending: Option<String>,
    /// Filters came from an update restart, so Settings' `defaultProject` leaves them alone.
    filters_restored: bool,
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
    /// The ask of the new session this window asked for, until `SessionCreated` answers it.
    pending_new: Option<u64>,
    pub overlays: Overlays,
    /// Zoom and pan state for the image preview lightbox.
    pub lightbox: Lightbox,
    /// The in-session find bar.
    pub find_bar: FindBar,
    focus: KeyFocus,
    /// `data.rows`' indices the filters admit, in list order, and a count of its changes for the virtual list.
    visible: Vec<usize>,
    /// How many sessions the list holds with no filter on: all but the registry's hidden ones.
    listed: usize,
    list_version: u64,
    /// The open session, unread when it opened or its window came to the front: reading it leaves it among the unread.
    held: Option<Held>,
    pub list_scroll: session_list::ListScroll,
    /// The open session's transcript: its view, turns, rows, folds and scroll.
    transcript: TranscriptView,
    /// Why the last link this window was handed was refused, until dismissed or another session shows.
    link_refused: Option<String>,
    /// A remote file sent to Zed, copied as `<machine>:<path>` should Zed fail after the failure count it saw.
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
    /// Additional windows to reopen once the first window mounts after an update restart.
    relaunch_extras: Vec<crate::update::RelaunchWindow>,
    /// The sidebar's Usage popover.
    usage: usage::UsagePeek,
    /// Live hosted sessions to re-claim for this window once its machine's capabilities arrive.
    relaunch_hosted: Vec<ccm_domain::SessionKey>,
}

/// The session `State::held` keeps among the unread, and its `turn_mark` when held: any turn since lets it go.
struct Held {
    id: SessionId,
    mark: (u64, Option<i64>),
}

impl State {
    /// The window keyed `key` (already open in `shared`), showing `session` once it mounts.
    pub fn new(shared: Arc<Shared>, key: WindowKey, session: Option<SessionId>) -> State {
        Self::new_restored(shared, key, session, None, None, Vec::new(), Vec::new())
    }

    /// `new`, with a restored sidebar, filters, hosted sessions to re-claim, and any sibling windows left to reopen.
    pub(crate) fn new_restored(
        shared: Arc<Shared>,
        key: WindowKey,
        session: Option<SessionId>,
        sidebar: Option<crate::update::RelaunchSidebar>,
        restored_filters: Option<crate::update::RelaunchFilters>,
        relaunch_extras: Vec<crate::update::RelaunchWindow>,
        relaunch_hosted: Vec<ccm_domain::SessionKey>,
    ) -> State {
        let defaults = Config::default();
        let sidebar = match sidebar {
            Some(restored) => {
                shared.sidebar(&key, restored);
                Sidebar::restored(restored)
            }
            None => Sidebar::new(&defaults.ui),
        };
        let filters_restored = restored_filters.is_some();
        let (filters, sort) = match restored_filters {
            Some(restored) => {
                shared.filters(&key, restored.clone());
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
            window_number: None,
            window_focused: false,
            default_unchecked: false,
            default_pending: None,
            filters_restored,
            relist_at: None,
            scheme: None,
            seen_windows: 0,
            listening: false,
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
            relaunch_extras,
            usage: usage::UsagePeek::default(),
            relaunch_hosted,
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

    /// How many sessions there are to show with no filter on.
    pub fn listed_len(&self) -> usize {
        self.listed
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

    /// The last failed command, but Open in Zed's, which shows under the filters.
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
        // A new session answered late, as after a lost connection, never takes the window from what was opened since.
        self.pending_new = None;
        self.show(Some(id.clone()));
    }

    /// What this window shows, which the backend's link router and status file follow; a refused link's notice goes.
    fn show(&mut self, session: Option<SessionId>) {
        if self.active != session {
            self.owe_reveal(session.clone());
            let was = std::mem::replace(&mut self.active, session.clone());
            self.overlays.close_surface(&Surface::Details);
            self.scroll_target = None;
            self.link_refused = None;
            self.shut_find();
            self.shared.send(Command::WindowShows { key: self.key.to_string(), session });
            self.open_transcript();
            if self.follow_mode() {
                self.rebuild_rows();
            }
            self.chat_shown(was);
            self.held = None;
            self.hold_active();
            self.seen_active();
            self.regroup();
        }
    }

    /// The open session is read up to its last turn, in every window, while this window has focus: a reply landing in
    /// a window behind another app or on another Space stays unread until the user comes back to it. A new session no
    /// list holds yet is read up to now, so its first reply has a mark to be newer than.
    fn seen_active(&mut self) {
        if !self.window_focused {
            return;
        }
        let Some(id) = self.active.clone() else { return };
        let at = match self.data.row(&id) {
            Some(row) => last_turn_ms(row),
            None if self.data.created.contains_key(&id) => self.shared.now_ms(),
            None => return,
        };
        if self.data.view(&id, at) {
            self.shared.viewed(&self.key, &id, at);
        }
    }

    pub fn shutdown(&mut self) {
        self.shared.backend().shutdown();
    }

    /// The rows the filters admit, grouped by tier in the sort's order; a picked row the filters hide leaves the
    /// selection. With a time filter set, the list is due again when the first listed row ages out of it.
    fn relist(&mut self) {
        self.list(true);
    }

    /// `relist` after a status moved: an unchanged order leaves the list as drawn.
    fn regroup(&mut self) {
        self.list(false);
    }

    /// A user's re-sort or filter: the open session leaves the unread for its true tier.
    fn resort(&mut self) {
        self.held = None;
        self.sync_relaunch_filters();
        self.relist();
    }

    pub(super) fn sync_relaunch_filters(&self) {
        self.shared.filters(
            &self.key,
            crate::update::RelaunchFilters {
                text: self.filters.text.text.clone(),
                project: self.filters.project.clone(),
                provider: self.filters.provider,
                machine: self.filters.machine.clone(),
                tags: self.filters.tags.clone(),
                window: self.filters.window,
                sort: self.sort,
            },
        );
    }

    fn list(&mut self, always: bool) {
        let unheld = |held: &Held| {
            Some(&held.id) != self.active.as_ref()
                || self.turn_mark(&held.id) != held.mark
                || self.data.row(&held.id).is_some_and(|r| matches!(self.status_tier(r), Tier::Waiting | Tier::Running | Tier::Background))
        };
        if self.held.as_ref().is_some_and(unheld) {
            self.held = None;
        }
        let (rows, meta, now) = (&self.data.rows, &self.data.meta, self.shared.now_ms());
        let labels: BTreeMap<&ccm_domain::MachineId, String> = if self.data.has_remotes() {
            rows.iter().map(|r| &r.machine).collect::<BTreeSet<_>>().into_iter().map(|m| (m, self.data.label_of(m))).collect()
        } else {
            BTreeMap::new()
        };
        let projects = &self.data.projects;
        let admits =
            |r: &SessionRow| self.filters.admits(r, self.place_of(r), meta, projects, labels.get(&r.machine).map(String::as_str), now);
        let mut visible: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| admits(r)).map(|(at, _)| at).collect();
        self.relist_at = self
            .filters
            .window
            .and_then(|w| visible.iter().filter_map(|&at| rows.get(at)).map(|r| last_turn_ms(r) + w.span_ms() + 1).min());
        self.sort.order(&mut visible, rows, meta, |r| self.project_name(r));
        tier::group(&mut visible, |at| rows.get(at).map_or(Tier::Other, |r| self.tier_of(r)));
        self.listed = rows
            .iter()
            .filter(|r| match self.place_of(r) {
                Place::Hidden => false,
                Place::Workspace(w) => !projects.tucked(w),
                Place::Stray => true,
            })
            .count();
        if !always && visible == self.visible {
            return;
        }
        let shown: BTreeSet<&SessionId> = visible.iter().filter_map(|&at| rows.get(at)).map(|r| &r.id).collect();
        self.selection.retain(|id| shown.contains(id));
        self.visible = visible;
        self.list_version += 1;
    }

    /// Holds the open session among the unread while it reads as unread, before it is marked read.
    fn hold_active(&mut self) {
        if let Some(id) = self.active.as_ref().filter(|id| self.data.row(id).is_some_and(|r| self.status_tier(r) == Tier::Unread)) {
            self.held = Some(Held { id: id.clone(), mark: self.turn_mark(id) });
        }
    }

    /// A turn on the held session since it was held, which may have run whole between this window's frames.
    fn held_turned(&self) -> bool {
        self.held.as_ref().is_some_and(|held| self.turn_mark(&held.id) != held.mark)
    }

    /// Moves with every turn `id` takes: its fold's count of prompts sent and turns started anywhere in the app, and its
    /// row's last turn, which a CLI outside the app moves too.
    fn turn_mark(&self, id: &SessionId) -> (u64, Option<i64>) {
        (self.data.chat_of(id).map_or(0, |c| c.turns), self.data.row(id).map(last_turn_ms))
    }

    fn tier_of(&self, row: &SessionRow) -> Tier {
        match self.status_tier(row) {
            Tier::Other if self.held.as_ref().is_some_and(|held| held.id == row.id) => Tier::Unread,
            live => live,
        }
    }

    fn status_tier(&self, row: &SessionRow) -> Tier {
        Tier::of(self.row_status(row))
    }

    /// A row's dot: an offline machine's last-known Running or Waiting session is a ring in the rest, an unread reply
    /// still unread.
    pub fn row_status(&self, row: &SessionRow) -> Status {
        let live = status(row, self.data.activity_of(&row.id), self.data.unread(row));
        match live {
            Status::Running | Status::Background | Status::Waiting if self.offline(&row.machine) => {
                if self.data.unread(row) {
                    Status::Unread
                } else {
                    Status::Offline
                }
            }
            live => live,
        }
    }

    /// How `machine` reads in this window; This Mac is always up.
    pub fn link_of(&self, machine: &ccm_domain::MachineId) -> catalog::Link {
        self.links.get(machine).copied().unwrap_or(catalog::Link::Up)
    }

    pub fn offline(&self, machine: &ccm_domain::MachineId) -> bool {
        self.link_of(machine) == catalog::Link::Offline
    }

    /// Takes each remote's link at the backend's clock; true when one moved, so the list regroups. The next change on
    /// its own is when the window wakes again.
    fn follow_links(&mut self, tx: &mut rune::Tx) -> bool {
        let now = self.shared.now_ms();
        let links: BTreeMap<_, _> = self.data.remotes().filter_map(|m| Some((m.id.clone()?, m.link(now)))).collect();
        if let Some(next) = self.data.remotes().filter_map(|m| m.next_change(now)).min() {
            tx.wake_after(std::time::Duration::from_millis((next - now).unsigned_abs()));
        }
        if links == self.links {
            return false;
        }
        self.links = links;
        self.relist();
        true
    }
}
