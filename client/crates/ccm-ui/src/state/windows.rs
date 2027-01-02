//! Session controller refresh, host recovery and inbox dispatch.

use std::collections::BTreeMap;
use std::time::Duration;

use ccm_core::Command;
use ccm_domain::backend::settings::UiConfig;
use ccm_domain::{MachineId, SessionId, WindowKey};
use rune::Tx;

use super::State;
use super::catalog::{Data, Versions};
use super::deletes;

use super::shared::WindowEvent;
use crate::list::ProjectPick;
use crate::list::lineage::child_counts;

pub fn setup(s: &mut State, waker: rune::Waker) {
    s.transcript.images.wake_with(waker.clone());
    if let Some(session) = s.active.clone() {
        s.shared.send(Command::WindowShows { key: s.key.to_string(), session: Some(session) });
        s.open_transcript();
    }

    s.chat_shown(None);
}

/// Flush pending Session work and schedule the next time filter boundary.
pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = s.place_unread();
    changed |= s.flush_transcript(now, tx);
    changed |= s.flush_find(now, tx);
    changed |= s.flush_copied(now, tx);
    changed |= s.flush_archive_note(now, tx);
    changed |= s.flush_turn_actions(now, tx);
    changed |= s.flush_chat(now, tx);
    changed |= s.flush_usage(now, tx);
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
    changed |= s.sync_update();
    changed |= s.follow_minute(tx);
    s.follow_relaunch_hosts();
    s.follow_list(tx);
    s.follow_inline(tx);
    changed | s.follow_reading()
}

impl State {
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

    /// Asks Rune to bring the window keyed `key` forward; false when it has no native handle in this process.
    pub fn focus_window(&mut self, key: &WindowKey) -> bool {
        self.shared.focus(key)
    }

    pub(crate) fn prepare_frame(&mut self, tx: &Tx) -> bool {
        self.chat.focus_free = tx.focused().is_none();
        self.refresh()
    }

    pub(super) fn refresh(&mut self) -> bool {
        let windows = self.shared.windows_version();
        let mut changed = windows != self.seen_windows;
        self.seen_windows = windows;
        if let Some(data) = self.shared.data_since(self.seen) {
            changed |= self.caught_up(data);
        }
        changed
    }

    // Only the visible transcript and shared host facts can make a chat event redraw this window.
    fn caught_up(&mut self, data: Data) -> bool {
        let (was, now) = (self.seen, data.versions);
        let shown = |d: &Data| self.active.as_ref().and_then(|id| d.chat.get(id)).map(|c| c.rev);
        let mut drawn = Versions { todos: was.todos, chat: was.chat, ..now } != was || shown(&self.data) != shown(&data);
        let highlighted = (now.projects != was.projects || now.sessions != was.sessions).then(|| self.highlighted_row()).flatten();
        let in_zed_menu = self.zed_highlighted();
        self.data = data;
        self.seen = now;
        if now.sessions != was.sessions || now.meta != was.meta || now.projects != was.projects {
            self.follow_workers();
        }
        if now.todos != was.todos || now.sessions != was.sessions || now.projects != was.projects {
            drawn |= self.follow_todos();
        }
        let seeded = self.data.settings.clone().filter(|_| was.settings == 0);
        if let Some(config) = &seeded {
            self.seed(&config.ui);
        }
        // A question closed before this run is known only once the meta is read, which may follow the transcript.
        if now.meta != was.meta {
            self.follow_archive_note();
            self.hand_over_live();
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
        if now.machines != was.machines && self.open_menu_kind() == Some(super::Menu::Browse) {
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
            self.follow_restoring();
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

    /// Once the machine owning it has listed and read its meta, a default project no top-level session is in is dropped, so
    /// a stale default never empties the list; a remote that has not answered yet never costs the user their default.
    fn check_default_project(&mut self) {
        if !self.default_unchecked {
            return;
        }
        if self.resolve_default() {
            self.relist();
        }
        let Some(pick) = self.filters.project.as_ref() else { return };
        // Until its machine's meta is read, a worker kept in the sidebar still reads as attached.
        let listed = |m: &ccm_domain::MachineId| self.data.docs_of(m).is_some_and(|d| d.listed && d.meta_read());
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
        if !registered && !self.top_level().any(|(_, r)| pick.admits(r, self.place_of(r), projects)) {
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

    pub(crate) fn heard(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::OpenSession { session, new_window: true } => {
                crate::windows::spawn(&self.shared, crate::WindowSpawn::showing(Some(session)));
            }
            WindowEvent::OpenSession { session, new_window: false } => {
                self.select(&session);
                self.shared.activate(&self.key);
            }
            WindowEvent::LinkRefused { url, reason } => match self.remote_link(&url) {
                // This Mac's router knows only its own sessions; a remote one the list holds opens here.
                Some(session) => {
                    self.select(&session);
                    self.shared.activate(&self.key);
                }
                None => self.link_refused = Some(format!("{url}: {reason}")),
            },
            WindowEvent::Show { session } => self.select(&session),
            WindowEvent::AskQuit(..) | WindowEvent::SpawnWindow { .. } | WindowEvent::ResolveDrafts(_) | WindowEvent::RestartForUpdate => {
                unreachable!("shell event")
            }
            WindowEvent::TodoResult { ask, outcome } => self.todo_answered(ask, outcome),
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
