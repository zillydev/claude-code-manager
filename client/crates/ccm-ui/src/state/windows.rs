//! A window's life as the backend's router sees it: opened (and its native number once the OS made it), listening for
//! links once its view mounts, what it shows, focused, closed. Further windows open through Rune's `open_window`,
//! each keyed by the domain's nonce allocator so a reused label never names an older window.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

use ccm_core::Command;
use ccm_domain::backend::settings::UiConfig;
use ccm_domain::{MachineId, SessionId, WindowKey};
use rune::{Tx, WindowSpec};

use super::State;
use super::catalog::{Data, Versions};
use super::deletes;
use super::guard::Closing;
use super::shared::WindowEvent;
use crate::list::ProjectPick;
use crate::list::lineage::child_counts;

/// `AppSpec::setup`, once per window: it wakes on backend events and tells the router it is open (and what it shows,
/// when it opened for a link); the first window asks for the list, settings and meta.
pub fn setup(s: &mut State, waker: rune::Waker) {
    s.transcript.images.wake_with(waker.clone());
    s.shared.set_waker(&s.key, waker);
    s.shared.send(Command::WindowOpened { key: s.key.to_string(), window_number: None });
    if let Some(session) = s.active.clone() {
        s.shared.send(Command::WindowShows { key: s.key.to_string(), session: Some(session) });
        s.open_transcript();
    }
    s.shared.load_once();
    s.chat_shown(None);
}

/// `AppSpec::poll`, at the start of every frame: what changed, the native chrome Settings' theme asks for, and the time
/// filter's next relist when a row ages out.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    s.chat.focus_free = tx.focused().is_none();
    let mut changed = s.refresh();
    changed |= s.place_unread();
    changed |= s.flush_transcript(now, tx);
    changed |= s.flush_find(now, tx);
    changed |= s.flush_copied(now, tx);
    changed |= s.flush_turn_actions(now, tx);
    changed |= s.flush_chat(now, tx);
    changed |= s.flush_usage(now, tx);
    let scheme = crate::tokens::color_scheme(&s.config().theme);
    if s.scheme != Some(scheme) {
        s.scheme = Some(scheme);
        tx.set_color_scheme(scheme);
    }
    if let Some(due) = s.relist_at {
        let left = due - s.shared.now_ms();
        if left <= 0 {
            s.relist();
            changed = true;
        } else {
            tx.wake_after(Duration::from_millis(left.unsigned_abs()));
        }
    }
    changed |= s.follow_links(tx);
    changed |= s.follow_escalation(tx);
    changed |= s.follow_zed_fallback(tx);
    changed |= s.follow_update(false, tx);
    changed |= s.follow_minute(tx);
    s.follow_relaunch_hosts();
    s.follow_list(tx);
    s.follow_inline(tx);
    changed | s.follow_reading()
}

impl State {
    /// The root's `on_mount`: the view can take a link now, so a link waiting for this window is delivered, and any
    /// sibling windows from an update restart open behind it.
    pub fn mounted(&mut self, tx: &mut Tx) {
        if !self.listening {
            self.listening = true;
            self.shared.send(Command::WindowListening { key: self.key.to_string() });
        }
        let extras = std::mem::take(&mut self.relaunch_extras);
        if !extras.is_empty() {
            let remaining = Arc::new(AtomicUsize::new(extras.len()));
            for extra in extras {
                self.open_window_restored(extra, Arc::clone(&remaining));
            }
        }
        tx.live_only();
    }

    /// Re-claims hosted sessions for this window once each target machine's daemon confirms `CLAIM_HOSTS`.
    fn follow_relaunch_hosts(&mut self) {
        if self.relaunch_hosted.is_empty() || (self.data.versions.machines == 0 && self.data.versions.sessions == 0) {
            return;
        }
        let mut by_machine: BTreeMap<MachineId, Vec<SessionId>> = BTreeMap::new();
        let mut pending = Vec::new();
        for key in std::mem::take(&mut self.relaunch_hosted) {
            match self.data.claims_hosts(&key.machine) {
                Some(true) => by_machine.entry(key.machine).or_default().push(key.id),
                Some(false) => {}
                None => pending.push(key),
            }
        }
        self.relaunch_hosted = pending;
        for (machine, sessions) in by_machine {
            self.shared.send_on(&machine, Command::ClaimHosts { key: self.key.to_string(), sessions });
        }
    }

    /// Opens a restored sibling window from an update restart, moving it to its saved Space before publishing its
    /// window number and returning focus to this window once all siblings finish moving.
    fn open_window_restored(&mut self, restored: crate::update::RelaunchWindow, remaining: Arc<AtomicUsize>) -> WindowKey {
        let session = restored.session.map(|s| s.id);
        let target_space = restored.space;
        let (key, app) = crate::another_window_restored(&self.shared, session, restored.sidebar, restored.filters, restored.hosted);
        self.shared.begin_restoring_focus(&key);
        let shared = Arc::clone(&self.shared);
        let ready_key = key.clone();
        let focus_key = self.key.clone();
        let app = app.on_ready(move |handle| {
            shared.finish_window_ready(ready_key.clone(), handle.clone(), target_space, Some((Arc::clone(&remaining), focus_key.clone())));
        });
        let mut spec = WindowSpec::from_app(key.to_string(), app);
        if let Some(placement) = restored.placement.filter(crate::update::valid_placement) {
            spec = spec.window_placement(placement);
        }
        let handle = rune::open_window(spec);
        // When restoring to a specific macOS Space, defer storing the handle until `on_ready` moves the window there
        // so `WindowOpened { window_number }` never publishes a CGWindowID on the wrong Space.
        if target_space.is_none() {
            self.shared.set_handle(&key, handle);
        }
        key
    }

    /// ⌘N: another window over the same shared state; its key.
    pub fn open_window(&mut self) -> WindowKey {
        self.open_window_showing(None)
    }

    /// Opens another window showing `session`, returning its key. Rune starts it at the end of the turn; a headless binary
    /// run hosts it under its key, and an in-process runtime only queues it, so the handle has no window number there.
    fn open_window_showing(&mut self, session: Option<SessionId>) -> WindowKey {
        let (key, app) = crate::another_window(&self.shared, session);
        let handle = rune::open_window(WindowSpec::from_app(key.to_string(), app));
        self.shared.set_handle(&key, handle);
        key
    }

    /// Asks Rune to bring the window keyed `key` forward; false when it has no native handle in this process.
    pub fn focus_window(&mut self, key: &WindowKey) -> bool {
        self.shared.focus(key)
    }

    /// Every open window's key across the app, oldest first.
    pub fn open_window_keys(&self) -> Vec<WindowKey> {
        self.shared.open_keys()
    }

    /// Takes the catalog parts that changed, this window's inbox and its native window number; true when the view must
    /// run again.
    pub(super) fn refresh(&mut self) -> bool {
        self.shared.absorb();
        let mut changed = self.number_known();
        let windows = self.shared.windows_version();
        changed |= windows != self.seen_windows;
        self.seen_windows = windows;
        if let Some(data) = self.shared.data_since(self.seen) {
            changed |= self.caught_up(data);
        }
        let inbox = self.shared.take_inbox(&self.key);
        changed |= !inbox.is_empty();
        inbox.into_iter().for_each(|event| self.heard(event));
        changed
    }

    /// Announces the native window's number once the OS gave it one: the status file names a host's window by it.
    fn number_known(&mut self) -> bool {
        let number = self.shared.window_number(&self.key);
        if number == self.window_number {
            return false;
        }
        self.window_number = number;
        if let Some(n) = number {
            self.shared.send(Command::WindowOpened { key: self.key.to_string(), window_number: Some(i64::from(n)) });
        }
        true
    }

    /// Takes the catalog's new parts; true when what this window draws moved. Another session's chat events move only
    /// `versions.chat`, and leave the view alone unless they changed the shown session's fold or a row's host facts
    /// (`versions.hosts`).
    fn caught_up(&mut self, data: Data) -> bool {
        let (was, now) = (self.seen, data.versions);
        let shown = |d: &Data| self.active.as_ref().and_then(|id| d.chat.get(id)).map(|c| c.rev);
        let drawn = Versions { chat: was.chat, ..now } != was || shown(&self.data) != shown(&data);
        let highlighted = (now.projects != was.projects || now.sessions != was.sessions).then(|| self.highlighted_row()).flatten();
        let in_zed_menu = self.zed_highlighted();
        self.data = data;
        self.seen = now;
        if now.sessions != was.sessions || now.meta != was.meta || now.projects != was.projects {
            self.follow_workers();
        }
        let seeded = self.data.settings.clone().filter(|_| was.settings == 0);
        if let Some(config) = &seeded {
            self.seed(&config.ui);
        }
        let remoded = (now.settings != was.settings || now.meta != was.meta) && self.follow_mode();
        if now.settings != was.settings {
            self.sync_drafts();
        }
        if now.outcomes != was.outcomes {
            self.follow_outcomes();
            self.follow_fork();
        }
        if now.automations != was.automations || now.outcomes != was.outcomes || now.projects != was.projects {
            self.follow_automations();
        }
        if now.sessions != was.sessions {
            self.children = child_counts(&self.data.rows);
            self.follow_reading();
        }
        if let Some(row) = highlighted.filter(|_| self.menu.picker.inline.is_none()) {
            self.follow_highlighted(&row);
        }
        self.seat_inline();
        self.follow_moved();
        self.check_default_project();
        if now.machines != was.machines && matches!(self.open_menu_kind(), Some(super::Menu::Browse { .. })) {
            self.relist_browsed();
        }
        self.follow_zed_menu(in_zed_menu.as_ref());
        let listed = now.sessions != was.sessions || now.meta != was.meta || now.projects != was.projects;
        if listed || seeded.is_some() {
            self.relist();
        } else if now.activity != was.activity || now.viewed != was.viewed || self.held_turned() {
            self.regroup();
        }
        if listed || remoded || now.pictures != was.pictures {
            self.rebuild_rows();
        }
        if listed || now.previews != was.previews {
            self.want_previews(listed);
            self.want_branch_points();
        }
        if now.composer != was.composer {
            self.composer_reloaded();
        }
        if now.composer != was.composer || now.pictures != was.pictures {
            self.follow_stash();
        }
        if now.chat != was.chat || now.composer != was.composer || now.pictures != was.pictures {
            self.follow_chat();
        }
        drawn
    }

    /// A window's first settings: its sidebar, project filter and provider filter start from them.
    fn seed(&mut self, ui: &UiConfig) {
        self.sidebar.seed(ui);
        self.shared.sidebar(&self.key, self.sidebar.snapshot());
        if !self.filters_restored {
            self.default_pending = Some(ui.default_project.clone()).filter(|s| !s.is_empty());
            self.default_unchecked = self.default_pending.is_some();
            self.filters.provider = ui.default_provider;
            self.resolve_default();
        }
        self.sync_relaunch_filters();
    }

    /// The default project once the machine it names is known; true when the filter took it.
    fn resolve_default(&mut self) -> bool {
        let Some(pick) = self.default_pending.as_ref().and_then(|s| ProjectPick::parse(s, &self.data.places())) else { return false };
        self.filters.project = Some(pick);
        self.default_pending = None;
        self.sync_relaunch_filters();
        true
    }

    /// Once the machine owning it has listed, a default project with no sessions left is dropped, so a stale default
    /// never empties the list; a remote that has not answered yet never costs the user their default.
    fn check_default_project(&mut self) {
        if !self.default_unchecked {
            return;
        }
        if self.resolve_default() {
            self.relist();
        }
        let Some(pick) = self.filters.project.as_ref() else { return };
        let listed = |m: &ccm_domain::MachineId| self.data.docs_of(m).is_some_and(|d| d.listed);
        let owners_listed = match pick {
            ProjectPick::Dir(folder) => listed(&folder.machine),
            ProjectPick::Space(_) | ProjectPick::Project(_) | ProjectPick::Other { space: Some(_) } => {
                listed(&ccm_domain::MachineId::Local) && self.data.versions.projects > 0
            }
            // A configured remote that has not answered yet has no id, and may hold the name's only sessions.
            ProjectPick::Name(_) | ProjectPick::Other { space: None } => {
                self.data.order().iter().all(listed) && self.data.remotes().all(|m| m.id.is_some())
            }
        };
        if !owners_listed {
            return;
        }
        self.default_unchecked = false;
        let projects = &self.data.projects;
        let registered = match pick {
            ProjectPick::Space(name) => projects.space(name).is_some(),
            ProjectPick::Project(id) => projects.workspace(id).is_some() || projects.repo(id).is_some(),
            _ => false,
        };
        if !registered && !self.data.rows.iter().any(|r| pick.admits(r, self.place_of(r), projects)) {
            self.filters.project = None;
            self.sync_relaunch_filters();
            self.relist();
        }
    }

    /// A deleted session leaves the window and a rekeyed one is followed to its new id; the answers to this window's
    /// deletes are kept to report what they refused or warned of, and the session it asked to create opens.
    fn follow_outcomes(&mut self) {
        self.follow_projects();
        self.follow_lazy();
        let gone = self.deletes.follow(&self.data.deleted);
        if let Some(asked) = self.pending_new
            && let Some(session) = self.data.created.iter().find(|(_, made)| made.ask == asked.ask).map(|(id, _)| id.clone())
        {
            self.pending_new = None;
            self.made_from_page(&session);
            self.created(session, asked.carries);
        }
        if let Some(to) = self.active.as_ref().and_then(|active| deletes::followed(active, &gone, &self.data.rekeyed)) {
            self.show(to);
        }
    }

    /// The remote session a `…://session/<id>` link names, when a remote machine lists it.
    fn remote_link(&self, url: &str) -> Option<SessionId> {
        let ccm_domain::DeepLink::Session(id) = ccm_domain::DeepLink::parse(url).ok()?;
        (self.data.machine_of(&id) != ccm_domain::MachineId::Local && self.data.row(&id).is_some()).then_some(id)
    }

    fn heard(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::OpenSession { session, new_window: true } => {
                self.open_window_showing(Some(session));
            }
            WindowEvent::OpenSession { session, new_window: false } => {
                self.select(&session);
                self.shared.focus(&self.key);
            }
            WindowEvent::LinkRefused { url, reason } => match self.remote_link(&url) {
                // This Mac's router knows only its own sessions; a remote one the list holds opens here.
                Some(session) => {
                    self.select(&session);
                    self.shared.focus(&self.key);
                }
                None => self.link_refused = Some(format!("{url}: {reason}")),
            },
            WindowEvent::Show { session } => self.select(&session),
            WindowEvent::AskQuit(reason, remotes) => self.ask(Closing::App(remotes), reason),
            WindowEvent::FirstSendFailed { target, error } => self.first_send_failed(&target, &error),
            WindowEvent::FindResults(page) => self.found(page),
            WindowEvent::FindRefused(errors) => self.find_refused(errors),
            WindowEvent::Transcript { view, transcript } => self.transcript_opened(view, *transcript),
            WindowEvent::TranscriptDelta { view, delta } => self.transcript_delta(view, delta),
            WindowEvent::AutomationLog(chunk) => self.log_read(chunk),
            WindowEvent::TranscriptFailed { view } => self.transcript_failed(view),
        }
    }
}
