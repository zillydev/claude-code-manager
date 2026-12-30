//! The transcript in the window's life: a shown session opens a fresh view and closes the last (and so do a rekey, a
//! delete and the window's close, through `State::show` and `on_close`); events for any other view drop; rows follow
//! the mode, the meta's bookmarks and the list's forks; a landing the transcript owes scrolls on the next poll; and the
//! scroll's geometry handlers, the jump buttons, folds and links land here.

use std::cell::RefCell;
use std::time::Duration;

use ccm_core::Command;
use ccm_domain::backend::chat::TurnOutcome;
use ccm_domain::backend::transcript::{ImageSource, Transcript, TranscriptDelta};
use ccm_domain::find::query::LocalDateTime;
use ccm_domain::marks::{RefKind, derived_refs};
use ccm_domain::{MachineId, SessionId, SessionRow};
use rune::Tx;

use super::{EstimateMetrics, FoldKey, Land, Landing, Sources, TranscriptView};
use crate::list::projects::Folder;
use crate::search::calendar::clock;
use crate::state::catalog::{SessionChat, ZedAnswer};
use crate::state::moment::{self, Moment};
use crate::state::{State, Surface, display_name};
use crate::tokens::size;
use crate::tokens::transcript::{JUMP_CENTRE_MAX, JUMP_TOP, delay};
use crate::transcript::paths::{self, Target};

/// The transcript's scroll viewport, which programmatic scrolls name.
pub const SCROLL: &str = "transcript-scroll";

impl State {
    pub fn transcript_view(&self) -> &TranscriptView {
        &self.transcript
    }

    /// The transcript this window shows, kept current by its deltas.
    pub fn transcript(&self) -> Option<&Transcript> {
        self.transcript.transcript()
    }

    /// The open transcript and the sidebar refresh independently. A rewound branch has its own context.
    pub fn live_context(&self, session: &SessionId) -> Option<u64> {
        if self.live_session()? != session {
            return None;
        }
        let tokens = self.transcript()?.stats.context_tokens;
        (tokens > 0).then_some(tokens)
    }

    /// The active session's transcript in a fresh view, the last one closed; nothing shown closes it.
    pub(in crate::state) fn open_transcript(&mut self) {
        self.open_transcript_at(None);
    }

    /// `open_transcript` at the rewound branch through message `branch`, or at the file's tip. A turn's menu and an
    /// image over the window name the last view's rows and images, so they close with it.
    pub(in crate::state) fn open_transcript_at(&mut self, branch: Option<String>) {
        self.overlays.close_where(|s| matches!(s, Surface::TurnMenu(_) | Surface::Lightbox(..)));
        let next = self.active.clone().map(|session| (self.shared.claim_view(&self.key), session));
        let left = self.transcript.session().filter(|s| next.as_ref().is_none_or(|(_, n)| n != *s)).cloned();
        let old = match &next {
            Some((view, session)) => self.transcript.opening(*view, session.clone(), branch.is_some()),
            None => self.transcript.closing(),
        };
        // The close routes by the view's machine, which releasing the view forgets.
        if let Some(old) = old {
            self.shared.send(Command::CloseTranscript { view: old });
            self.shared.release_view(old);
        }
        if let Some((view, session)) = next {
            self.shared.view_on(view, &session);
            self.shared.send(Command::OpenTranscript { view, session, branch });
        }
        if let Some(left) = left {
            self.shared.release_held(&left, None);
        }
    }

    /// The window closes: its view with it.
    pub(in crate::state) fn close_transcript(&mut self) {
        if let Some(old) = self.transcript.closing() {
            self.shared.send(Command::CloseTranscript { view: old });
            self.shared.release_view(old);
        }
    }

    pub(in crate::state) fn transcript_opened(&mut self, view: u64, transcript: Transcript) {
        if self.transcript.opened(view, transcript) {
            self.rebuild_rows();
            self.hand_over_live();
            self.take_handoff();
            if let Some(session) = self.transcript.session().cloned() {
                self.shared.release_held(&session, self.ran_pick().as_ref());
            }
        }
    }

    /// The backend could not open `view`: prompts held for it leave on what is stored.
    pub(in crate::state) fn transcript_failed(&mut self, view: u64) {
        if self.transcript.open_failed(view)
            && let Some(session) = self.transcript.session().cloned()
        {
            self.shared.release_held(&session, None);
        }
    }

    pub(in crate::state) fn transcript_delta(&mut self, view: u64, delta: TranscriptDelta) {
        if self.transcript.delta(view, delta) {
            self.rebuild_rows();
            self.hand_over_live();
        }
    }

    /// The session whose live turn this view draws: none on a rewound branch, which is not the file's tip.
    fn live_session(&self) -> Option<&SessionId> {
        self.transcript.session().filter(|_| !self.transcript.branched())
    }

    /// The fold lets go of what the shown file holds.
    pub(in crate::state) fn hand_over_live(&self) {
        if let Some(id) = self.live_session().filter(|_| !self.transcript.turns().is_empty()) {
            self.shared.hand_over(id, self.transcript.turns());
        }
    }

    /// The live tail again from the shown session's fold; the rows again first when a turn started or ended there.
    pub(in crate::state) fn follow_live(&mut self) {
        if (self.session_running(), self.turn_opening()) != (self.transcript.running(), self.transcript.turn_opening()) {
            return self.rebuild_rows();
        }
        let fold = self.live_session().and_then(|id| self.data.chat.get(id)).cloned();
        let ended = |c: &SessionChat| c.activity.as_ref().and_then(|a| a.ended).map(|e| e.outcome);
        let stopped = fold.as_ref().is_some_and(|c| !c.busy() && ended(c) == Some(TurnOutcome::Stopped));
        let shared = &self.shared;
        let clocks = RefCell::new(std::mem::take(&mut self.transcript.clocks));
        let fmt_clock = |at: Option<i64>| {
            let Some(ms) = at else { return "--:--".to_owned() };
            let mut clocks = clocks.borrow_mut();
            let said = clocks.entry(ms).or_insert_with(|| {
                let local = LocalDateTime::from_epoch_secs(ms.div_euclid(1000), shared.backend().utc_offset_min(ms));
                local.map_or_else(|| "--:--".to_owned(), clock)
            });
            said.clone()
        };
        self.transcript.live_with_clock(fold.as_ref().map(|c| &c.live), stopped, self.mode, &fmt_clock);
        self.transcript.clocks = clocks.into_inner();
    }

    /// A turn runs in the live session, by its host's fold, or by the list for a session another process runs.
    fn session_running(&self) -> bool {
        let Some(id) = self.live_session() else { return false };
        self.data.chat.get(id).is_some_and(|c| c.busy()) || self.data.row(id).is_some_and(|r| r.state.is_busy())
    }

    /// The running turn wrote no reply yet: its host starts for it, or the file does not hold its opening prompt.
    fn turn_opening(&self) -> bool {
        let fold = self.live_session().and_then(|id| self.data.chat.get(id));
        fold.is_some_and(|c| c.starting() || c.live.opening_unheld(self.transcript.turns()))
    }

    /// Keeps the height cache's unmeasured row metrics aligned with the current theme, reading width and mode.
    fn sync_estimate_metrics(&mut self) -> bool {
        let t = crate::tokens::theme(self.config(), false);
        let text_w = self.transcript.text_w(&t);
        self.transcript.set_estimate_metrics(EstimateMetrics::from_theme(&t, text_w, self.mode))
    }

    /// The rows again, after the turns, the mode, the folds, the bookmarks, the list's forks or the session's run changed.
    pub(in crate::state) fn rebuild_rows(&mut self) {
        self.sync_estimate_metrics();
        let (data, shared, mode) = (&self.data, &self.shared, self.mode);
        let Some(id) = self.transcript.session().cloned() else { return };
        let derived = derived_refs(&data.rows, &id);
        let bookmarks = data.meta.sessions.get(id.as_str()).map_or(&[][..], |m| m.bookmarks.as_slice());
        let lineage = data.row(&id).map(|r| &r.lineage);
        let chip = |session: &SessionId, kind: RefKind| {
            let row = data.row(session)?;
            Some(chip_label(row, kind, data.meta.sessions.get(session.as_str())))
        };
        // Every rebuild reads each kept turn's time: the zone lookup and its formatting run once per turn and view.
        let clocks = RefCell::new(std::mem::take(&mut self.transcript.clocks));
        let clock = |at: Option<i64>| {
            let Some(ms) = at else { return "--:--".to_owned() };
            let mut clocks = clocks.borrow_mut();
            let said = clocks.entry(ms).or_insert_with(|| {
                let local = LocalDateTime::from_epoch_secs(ms.div_euclid(1000), shared.backend().utc_offset_min(ms));
                local.map_or_else(|| "--:--".to_owned(), clock)
            });
            said.clone()
        };
        let empty = std::collections::BTreeMap::new();
        let machine = self.transcript().map(|t| t.machine.clone());
        let pictures = machine.as_ref().and_then(|m| data.turn_pictures.get(m)).unwrap_or(&empty);
        let (find, cwd) = (self.find_bar.query(), data.row(&id).and_then(|r| r.cwd.as_deref()));
        let (running, opening) = (self.session_running(), self.turn_opening());
        let sources =
            Sources { mode, derived: &derived, bookmarks, lineage, chip: &chip, clock: &clock, find, cwd, pictures, running, opening };
        let wanted = self.transcript.rebuild(&sources);
        self.transcript.clocks = clocks.into_inner();
        if let Some(machine) = machine
            && !wanted.is_empty()
        {
            self.shared.want_turn_pictures(machine, wanted);
        }
        self.follow_card_shots();
        if self.transcript.relocate_miss() {
            self.shared.wake(&self.key);
        }
        self.follow_live();
    }

    /// Lands the transcript where it owes (a new session's bottom, a jump's message), and ends a jump's flash; true
    /// when what draws changed.
    pub(in crate::state) fn flush_transcript(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        // A step's landing scrolled: polls read where it left the view until that holds still.
        if self.transcript.land.is_none() && self.transcript.step_waits() && !self.transcript.step_landed() {
            tx.wake_after(Duration::ZERO);
        }
        changed |= self.sync_estimate_metrics();
        changed |= self.transcript.settle_lane();
        changed |= self.transcript.settle_ruler();
        if self.transcript.images.ripen() {
            self.rebuild_rows();
            changed = true;
        }
        // The first unread reply is known only once the list says how far the session was read.
        let waits = matches!(self.transcript.land, Some(Land::Newest)) && !self.knows_reading();
        match if waits { None } else { self.transcript.take_landing() } {
            Some(Landing::Bottom) => {
                tx.scroll_to_bottom_instant(SCROLL);
                changed = true;
            }
            Some(Landing::Row(at)) => {
                self.land_on(at, tx);
                changed = true;
            }
            Some(Landing::Keep(key, at)) => {
                tx.scroll_key_to(key, at);
                changed = true;
            }
            Some(Landing::Stay) => changed = true,
            None => {}
        }
        changed | moment::flush(&mut self.transcript.flash, delay::FLASH, now, tx)
    }

    /// Scrolls to row `at` (centred, or its top near the viewport's when it is taller than most of it) and flashes it. A
    /// landing that ends at the bottom follows it from there, as any scroll to the bottom does.
    fn land_on(&mut self, at: usize, tx: &mut Tx) {
        let chrome = crate::tokens::theme(self.config(), false).header_h + size::BORDER;
        let tv = &mut self.transcript;
        let Some(row) = tv.rows.get(at) else { return };
        let turn = tv.transcript.as_ref().and_then(|t| t.turns.get(row.turn));
        let tall = tv.scroll.viewport_h(chrome).is_some_and(|h| tv.heights.height(row, turn) > h * JUMP_CENTRE_MAX);
        if tall {
            tx.scroll_key_to(row.key.clone(), JUMP_TOP);
        } else {
            tx.scroll_center_in_instant(SCROLL, row.key.clone());
        }
        tv.flash = Some(Moment::new(row.key.clone()));
    }

    /// Lands on `message` once the transcript draws: a bookmark's or a find hit's.
    pub(in crate::state) fn jump_to(&mut self, message: String) {
        self.transcript.jump_to(message);
        self.shared.wake(&self.key);
    }

    /// The scroll's report of whether it shows its bottom.
    pub fn transcript_at_bottom(&mut self, at: bool) -> bool {
        self.transcript.scroll.bottom(at) | self.follow_reading()
    }

    pub fn transcript_viewport(&mut self, rect: [f32; 4], tx: &mut Tx) {
        let changed = self.transcript.scroll.viewport_at(rect) | self.sync_estimate_metrics();
        if !changed {
            tx.live_only();
        }
    }

    pub fn transcript_content(&mut self, rect: [f32; 4], tx: &mut Tx) {
        if !self.transcript.scroll.content_at(rect) {
            tx.live_only();
        }
    }

    /// Row `key` laid out at `rect`, for the height cache: the next poll places the lane's and find ruler's ticks
    /// again when its height moved (this frame's poll, once the rows have reported).
    pub fn row_measured(&mut self, key: &str, rect: [f32; 4], tx: &mut Tx) {
        if self.transcript.heights.measured(key, rect) {
            let moved = self.transcript.lane_moved() | self.transcript.ruler_moved();
            if moved {
                tx.request_poll();
            }
        }
        if !(self.transcript.is_first_unread(key) && self.transcript.unread_moved()) {
            tx.live_only();
        }
    }

    /// Landing `landing`'s mark laid out: the scroll has said where that landing left it.
    pub fn transcript_landed(&mut self, landing: u64, tx: &mut Tx) {
        if !(self.transcript.settle(landing) && self.follow_reading()) {
            tx.live_only();
        }
    }

    /// The mark lane's strip laid out at `rect`: its ticks down its height, the view run only when they merge anew.
    pub fn lane_laid_out(&mut self, rect: [f32; 4], tx: &mut Tx) {
        if !self.transcript.lane_sized(rect[3]) {
            tx.live_only();
        }
    }

    /// Find's overview ruler laid out at `rect`: its ticks down its height, the view run only when thinning changes.
    pub fn ruler_laid_out(&mut self, rect: [f32; 4], tx: &mut Tx) {
        if !self.transcript.ruler_sized(rect[3]) {
            tx.live_only();
        }
    }

    /// The list's report of the rows the viewport shows, which a ⌘]/⌘[ step measures the view's top by and ↓ finds the
    /// first unread reply by.
    pub fn transcript_showing(&mut self, rows: std::ops::Range<usize>) -> bool {
        self.transcript.scroll.showing(rows);
        self.transcript.unread_moved()
    }

    /// ↑: to the very top.
    pub fn jump_top(&mut self, tx: &mut Tx) {
        tx.scroll_to_instant(SCROLL, size::ZERO, size::ZERO);
    }

    /// ↓: to the first unread reply's top while that is still below, else to the newest turn, which the scroll follows
    /// from there.
    pub fn jump_latest(&mut self, tx: &mut Tx) {
        match &self.transcript.unread.first {
            Some((_, key)) if self.transcript.unread.ahead => tx.scroll_key_to(key.clone(), JUMP_TOP),
            _ => tx.scroll_to_bottom_instant(SCROLL),
        }
    }

    /// The reader opened or closed a part; closing one find holds open keeps it closed while find's active match
    /// stays on its row.
    pub fn set_fold(&mut self, key: FoldKey, open: bool) {
        self.set_folds(vec![key], open);
    }

    /// The diff an open card draws under `key`, which its `DiffView` writes its selection and folds to.
    pub fn transcript_diff_mut(&mut self, key: &str) -> &mut rune_kit::diff::DiffState {
        self.transcript.diff_mut(key)
    }

    /// The reader pressed a card's header: every part of it opens, or closes.
    pub fn set_folds(&mut self, keys: Vec<FoldKey>, open: bool) {
        for key in keys {
            if !open && self.transcript.folds.is_revealed(&key) {
                self.transcript.search.keep_closed(key.clone());
            }
            self.transcript.folds.set(key, open);
        }
        self.rebuild_rows();
    }

    /// Shows image `id` over the window at Fit, resetting any prior zoom or pan.
    pub fn open_image(&mut self, id: u64) {
        self.open_image_with(id, ImageSource::Live);
    }

    /// Shows image `id` over the window at Fit with its snapshot status (`Live`, `Archived`, `Snapshot`).
    pub fn open_image_with(&mut self, id: u64, source: ImageSource) {
        self.lightbox.reset();
        self.overlays.open(Surface::Lightbox(id, source));
    }

    pub fn close_image(&mut self) {
        self.lightbox.reset();
        self.overlays.close_where(|s| matches!(s, Surface::Lightbox(..)));
    }

    /// The reader lifted a clamped body to its whole text, or put the clamp back.
    pub fn toggle_lift(&mut self, key: FoldKey) {
        self.transcript.folds.toggle_lift(key);
        self.rebuild_rows();
    }

    /// A link pressed in a reply: a web link opens in the browser, a file (a path in inline code or a link to one) shows
    /// selected in Finder, resolved against the session's folder (or opens its archived snapshot in the lightbox when
    /// the local file is gone); a remote session's file opens in Zed over SSH at its line, never in Finder.
    pub fn open_link(&mut self, url: &str, tx: &mut Tx) {
        self.open_link_at(url, None, tx);
    }

    /// `open_link` from reply block `at`, so a deleted local image opens that block's pinned snapshot in the lightbox.
    pub fn open_link_at(&mut self, url: &str, at: Option<(&str, usize)>, tx: &mut Tx) {
        let machine = self.transcript.session().map(|id| self.data.machine_of(id)).unwrap_or_default();
        let cwd = self.transcript.session().and_then(|id| self.data.row(id)).and_then(|r| r.cwd.as_deref());
        let home = self.data.home_of(&machine);
        match paths::target(url, cwd, home) {
            Some(Target::Web(url)) => drop(tx.open_url(&url)),
            Some(Target::File(path)) if machine == MachineId::Local => {
                if !path.exists()
                    && let Some((id, source)) = self.transcript.image_for_path(&path, home, at)
                {
                    self.open_image_with(id, source);
                } else {
                    let _ = tx.reveal_path(path);
                }
            }
            Some(Target::File(path)) => self.open_remote_file(machine, path.display().to_string(), paths::line_in(url), tx),
            None => {}
        }
    }

    /// Opens a remote file in Zed over SSH; should Zed be missing (or the machine have no SSH destination), its
    /// `<machine>:<path>` goes to the clipboard instead.
    fn open_remote_file(&mut self, machine: MachineId, path: String, line: Option<u32>, tx: &mut Tx) {
        let named = format!("{}:{path}", self.data.label_of(&machine));
        if self.data.ssh_target(&machine).is_none() {
            tx.copy(named.clone());
            self.link_refused = Some(format!("Copied {named}"));
            return;
        }
        self.zed_fallback = self.send_to_zed(&Folder { machine, path }, line).map(|ticket| (named, ticket));
    }

    /// Zed answered a remote file's open with a failure: the file's `<machine>:<path>` goes to the clipboard, and the
    /// notice saying so stands in for the failure's own.
    pub(in crate::state) fn follow_zed_fallback(&mut self, tx: &mut Tx) -> bool {
        let Some((named, ticket)) = self.zed_fallback.take() else { return false };
        match self.shared.answer_zed(ticket) {
            ZedAnswer::Waiting => {
                self.zed_fallback = Some((named, ticket));
                false
            }
            ZedAnswer::Superseded => false,
            ZedAnswer::Failed(failure) => {
                self.link_refused = Some(format!("{} Copied {named} instead.", failure.error));
                tx.copy(named);
                // This frame draws from the copy taken before the failure went.
                self.data.zed_failure = None;
                true
            }
        }
    }
}

/// A fork's chip names it by its fork label, else as the list does; a copy's by its name.
fn chip_label(row: &SessionRow, kind: RefKind, meta: Option<&ccm_domain::backend::meta::SessionMeta>) -> String {
    let label = row.lineage.fork_label.as_deref().map(str::trim).filter(|l| !l.is_empty() && kind == RefKind::Forked);
    label.map_or_else(|| display_name(row, meta).0, str::to_owned)
}
