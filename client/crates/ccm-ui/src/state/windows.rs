//! A window's life as the backend's router sees it: opened (and its native number once the OS made it), listening for
//! links once its view mounts, what it shows, focused, closed. Further windows open through Rune's `open_window`,
//! each keyed by the domain's nonce allocator so a reused label never names an older window.

use std::sync::Arc;
use std::time::Duration;

use ccm_core::Command;
use ccm_domain::backend::settings::UiConfig;
use ccm_domain::{SessionId, WindowKey};
use rune::{Tx, WindowSpec};

use super::State;
use super::catalog::{Data, Versions};
use super::guard::Closing;
use super::shared::WindowEvent;
use crate::list::ProjectPick;
use crate::list::lineage::child_counts;

/// `AppSpec::setup`, once per window: it wakes on backend events and tells the router it is open (and what it shows,
/// when it opened for a link); the first window asks for the list, settings and meta.
pub fn setup(s: &mut State, waker: rune::Waker) {
    s.shared.backend().add_waker(waker.clone());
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
    s.shared.backend().frame_clock(now);
    s.chat.focus_free = tx.focused().is_none();
    let mut changed = s.refresh();
    changed |= s.flush_transcript(now, tx);
    changed |= s.flush_find(now, tx);
    changed |= s.flush_copied(now, tx);
    changed |= s.flush_turn_actions(now, tx);
    changed |= s.flush_chat(now, tx);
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
    changed
}

impl State {
    /// The root's `on_mount`: the view can take a link now, so a link waiting for this window is delivered.
    pub fn mounted(&mut self, tx: &mut Tx) {
        if !self.listening {
            self.listening = true;
            self.shared.send(Command::WindowListening { key: self.key.to_string() });
        }
        tx.live_only();
    }

    /// ⌘N: another window over the same shared state; its key.
    pub fn open_window(&mut self) -> WindowKey {
        self.open_window_showing(None)
    }

    /// Opens another window showing `session`, returning its key. Rune starts it at the end of the turn; a headless run
    /// opens nothing, and the handle then has no window number.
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
    /// `versions.chat`, and leave the view alone unless they changed the shown session's fold.
    fn caught_up(&mut self, data: Data) -> bool {
        let (was, now) = (self.seen, data.versions);
        let shown = |d: &Data| self.active.as_ref().and_then(|id| d.chat.get(id)).map(|c| c.rev);
        let drawn = Versions { chat: was.chat, ..now } != was || shown(&self.data) != shown(&data);
        self.data = data;
        self.seen = now;
        let seeded = self.data.settings.clone().filter(|_| was.settings == 0);
        let remoded = seeded.as_ref().is_some_and(|config| self.seed(&config.ui, &config.appearance.default_mode));
        if now.settings != was.settings {
            self.sync_drafts();
        }
        if now.outcomes != was.outcomes {
            self.follow_outcomes();
            self.follow_fork();
        }
        if now.sessions != was.sessions {
            self.children = child_counts(&self.data.rows);
            self.seen_active();
        }
        self.check_default_project();
        let listed = now.sessions != was.sessions || now.meta != was.meta;
        if listed || seeded.is_some() {
            self.relist();
        }
        if listed || remoded || now.pictures != was.pictures {
            self.rebuild_rows();
        }
        if listed || now.previews != was.previews {
            self.want_previews(listed);
        }
        if now.composer != was.composer {
            self.composer_reloaded();
        }
        if now.chat != was.chat || now.composer != was.composer || now.pictures != was.pictures {
            self.follow_chat();
        }
        drawn
    }

    /// A window's first settings: its sidebar, appearance mode and project filter start from them. Whether the mode
    /// changed, so the rows rebuild once with the rest.
    fn seed(&mut self, ui: &UiConfig, mode: &str) -> bool {
        self.sidebar.seed(ui);
        let remoded = self.adopt_mode(mode);
        self.filters.project = ProjectPick::parse(&ui.default_project, self.shared.home());
        self.default_unchecked = self.filters.project.is_some();
        remoded
    }

    /// Once the list is in, a default project with no sessions left is dropped, so a stale default never empties it.
    fn check_default_project(&mut self) {
        if !self.default_unchecked || self.data.versions.sessions == 0 {
            return;
        }
        self.default_unchecked = false;
        if self.filters.project.as_ref().is_some_and(|p| !self.data.rows.iter().any(|r| p.admits(r))) {
            self.filters.project = None;
            self.relist();
        }
    }

    /// A deleted session leaves the window and a rekeyed one is followed to its new id; the answer to this window's
    /// delete is kept to report, and the session it asked to create opens.
    fn follow_outcomes(&mut self) {
        if let Some((asked, before)) = &self.pending_delete
            && let Some(done) = self.data.deleted.clone().filter(|d| before.as_ref().is_none_or(|b| !Arc::ptr_eq(b, d)))
            && done.sessions.iter().chain(done.refused.iter().map(|(id, _)| id)).any(|id| asked.contains(id))
        {
            self.pending_delete = None;
            self.delete_report = Some(done);
        }
        if let (Some((provider, cwd, before)), Some((session, made_by, made_in, _))) = (&self.pending_new, &self.data.created)
            && (provider, cwd) == (made_by, made_in)
            && before.as_ref() != Some(session)
        {
            let session = session.clone();
            self.pending_new = None;
            self.created(session);
        }
        let Some(active) = &self.active else { return };
        if self.data.deleted.as_ref().is_some_and(|d| d.sessions.contains(active)) {
            self.show(None);
        } else if let Some(to) = self.data.rekeyed.get(active).cloned() {
            self.show(Some(to));
        }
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
            WindowEvent::LinkRefused { url, reason } => self.link_refused = Some(format!("{url}: {reason}")),
            WindowEvent::Show { session } => self.select(&session),
            WindowEvent::AskQuit(reason) => self.ask(Closing::App, reason),
            WindowEvent::FindResults(page) => self.found(page),
            WindowEvent::FindRefused(errors) => self.find_refused(errors),
            WindowEvent::Transcript { view, transcript } => self.transcript_opened(view, *transcript),
            WindowEvent::TranscriptDelta { view, delta } => self.transcript_delta(view, delta),
        }
    }
}
