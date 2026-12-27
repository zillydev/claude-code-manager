//! The open session's transcript in one window: the live `OpenTranscript` view number and what it answered, kept
//! current by its deltas; the rows the mode draws from it; the reader's folds; the height cache; and where the scroll
//! is. `open.rs` wires it to the window's `State` (the backend, the catalog, the mode); this module is the transcript's
//! own rules.
//!
//! - One open per window: a session shown claims a fresh view, and an event for any other view is dropped.
//! - Deltas are exact: turns replace from `from`, results settle their calls, folding one twice changes nothing.
//! - Rows are a pure function of the turns, mode, folds, find's reveal and the marks; a turn keeps its row key.

mod diffs;
pub mod folds;
pub mod found;
pub mod heights;
mod hovers;
pub mod images;
mod jumps;
mod landing;
mod lane;
pub mod live;
mod memory;
mod open;
pub mod parts;
pub mod rows;
mod ruler;
pub mod scroll;
pub mod shots;
#[cfg(test)]
mod tests;
pub mod unread;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ccm_domain::backend::transcript::{ImageSource, Transcript, TranscriptDelta, Turn, TurnImageKey, TurnKind};
use ccm_domain::jump::Located;
use ccm_domain::marks::{self, ForkRef, MarkInput, Marks, RefKind};
use ccm_domain::{LineageRefs, Provider, SessionId, appearance::Mode, rows::row_keys};

use crate::state::catalog::TurnPicture;
use crate::state::moment::Moment;
use crate::transcript::tables::Tables;

pub use diffs::{Diffs, FoundLine, changes_key, diff_key, open_diffs};
pub use folds::{FoldKey, Folds, Part};
pub use found::{Found, Hit, Query, Search};
pub use heights::{EstimateMetrics, Heights, Tops};
pub use hovers::{Hovers, acts};
pub use images::{Images, Pic, Thumb};
use landing::Landing;
pub use lane::{LaneMark, LaneTick};
pub use open::SCROLL;
pub use parts::{CardRef, Parts};
pub use rows::{ForkChip, Gap, OriginSays, Row, RowInput, RowKind, Slot, TurnRev, TurnRow};
pub use ruler::Tick;
pub use scroll::{Buttons, Land, Scroll};
pub use shots::{Pictures, Reads, Shot, Shots};

/// What the rows read from the window besides the transcript: the mode, the marks' sources and how to name a session
/// and a time.
pub struct Sources<'a> {
    pub mode: &'static Mode,
    pub derived: &'a [ForkRef],
    pub bookmarks: &'a [String],
    pub lineage: Option<&'a LineageRefs>,
    pub chip: &'a dyn Fn(&SessionId, RefKind) -> Option<String>,
    pub clock: &'a dyn Fn(Option<i64>) -> String,
    /// The find bar's query while it is open.
    pub find: Option<Query<'a>>,
    /// The session's folder and the turn-scoped image files read so far, which its replies' images draw from.
    pub cwd: Option<&'a str>,
    pub pictures: &'a BTreeMap<TurnImageKey, TurnPicture>,
    /// A turn runs in the session: its last reply's calls with no result yet are still running.
    pub running: bool,
    /// The running turn wrote no reply yet (its host starts, or its opening prompt is only live): the file's last reply
    /// is a turn's before, which has ended.
    pub opening: bool,
}

/// A jump to a message the drawn rows do not hold: the mode hides it, or it is on a rewound branch. The banner that
/// offers the way to it is the find and jump layer's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Miss {
    pub message: String,
    pub located: Located,
}

#[derive(Default)]
pub struct TranscriptView {
    view: Option<u64>,
    session: Option<SessionId>,
    /// The view asked for a rewound branch, which its answer names.
    branched: bool,
    /// The backend could not open the view: no transcript is coming.
    failed: bool,
    transcript: Option<Transcript>,
    /// Each turn's key on the page (`rows::row_keys`) and the revision of its content.
    keys: Vec<String>,
    revs: Vec<TurnRev>,
    next_rev: u64,
    /// Bumps whenever the rows change (a turn, a fold, the mode, find, a mark or a chip): the virtual list's version.
    version: u64,
    /// Bumps when row counts, keys or unmeasured height estimates may change (not on in-place find highlight steps).
    estimates_version: u64,
    /// The turn indexes the mode keeps, the marks over them, and the rows drawn from both.
    kept: Vec<usize>,
    marks: Marks,
    rows: Vec<Row>,
    folds: Folds,
    pub heights: Heights,
    pub scroll: Scroll,
    land: Option<Land>,
    /// A landing has scrolled this view, so a missed jump leaves the reader where they are.
    landed: bool,
    /// The last landing's number, counted across views, and whether `scroll` has said where it left this one.
    landing: u64,
    settled: bool,
    /// The finished replies the user has not read, as ↓ counts them.
    unread: unread::Unread,
    /// The row a jump landed on, flashed for a moment.
    flash: Option<Moment<String>>,
    miss: Option<Miss>,
    /// Each turn time drawn so far, by its epoch milliseconds.
    clocks: HashMap<i64, String>,
    /// Each turn's cards and images, the images decoded, and the diffs open cards draw.
    parts: Parts,
    pub images: Images,
    pictures: Pictures,
    diffs: Diffs,
    /// Each table-holding source's layout before the width, which a resize keeps.
    tables: std::rc::Rc<Tables>,
    /// Find's matches over the drawn rows, and its ruler's marks over them.
    search: Search,
    ruler: ruler::Ruler,
    /// The mark lane's marks over the drawn rows, and the last ⌘]/⌘[ step.
    lane: lane::Lane,
    step: Option<lane::Step>,
    /// Each prompt's and reply's hover, which its head's actions draw at.
    hovers: Hovers,
    /// The live tail after the settled rows.
    tail: live::Tail,
    /// The rows were built with a turn running (`Sources::running`) and with it still opening (`Sources::opening`).
    running: bool,
    opening: bool,
    /// Where each session was last scrolled, which outlives the view.
    memory: memory::Memory,
}

impl TranscriptView {
    /// The live view number, once one is open.
    pub fn view(&self) -> Option<u64> {
        self.view
    }

    pub fn session(&self) -> Option<&SessionId> {
        self.session.as_ref()
    }

    pub fn transcript(&self) -> Option<&Transcript> {
        self.transcript.as_ref()
    }

    pub fn turns(&self) -> &[Turn] {
        self.transcript.as_ref().map_or(&[], |t| &t.turns)
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn estimates_version(&self) -> u64 {
        self.estimates_version
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn row(&self, at: usize) -> Option<&Row> {
        self.rows.get(at)
    }

    /// Row `at`'s element key (the live tail's after the settled rows'), or nothing past the end.
    pub fn row_key(&self, at: usize) -> &str {
        self.entry(at).map_or("", |r| r.key.as_str())
    }

    /// Row `at`'s unmeasured height estimate (settled or live tail), shared with Rune's `virtual_row_estimates`.
    pub fn row_estimate(&self, at: usize) -> f32 {
        let Some(row) = self.entry(at) else { return crate::tokens::transcript::estimate::ROW };
        self.heights.estimate(row, self.turns().get(row.turn))
    }

    /// Updates the layout/theme metrics used for unmeasured row estimates; true when they changed.
    pub(super) fn set_estimate_metrics(&mut self, metrics: EstimateMetrics) -> bool {
        if !self.heights.set_metrics(metrics) {
            return false;
        }
        self.estimates_version += 1;
        self.lane_moved();
        self.ruler_moved();
        true
    }

    /// Each settled row's top and the whole list's height (live tail included).
    pub fn row_tops(&self) -> std::rc::Rc<Tops> {
        self.heights.tops(&self.rows, &self.tail.rows, self.turns(), self.estimates_version)
    }

    pub fn kept(&self) -> &[usize] {
        &self.kept
    }

    pub fn marks(&self) -> &Marks {
        &self.marks
    }

    pub fn folds(&self) -> &Folds {
        &self.folds
    }

    pub fn search(&self) -> &Search {
        &self.search
    }

    pub fn flashing(&self) -> Option<&str> {
        self.flash.as_ref().map(|m| m.what.as_str())
    }

    pub fn miss(&self) -> Option<&Miss> {
        self.miss.as_ref()
    }

    /// The rewound branch this view shows, by its leaf message; `None` at the file's tip.
    pub fn branch(&self) -> Option<&str> {
        self.transcript.as_ref()?.branch.as_deref()
    }

    /// Whether this view is of a rewound branch, or asked for one and waits for it.
    pub fn branched(&self) -> bool {
        self.branched
    }

    /// A view is open whose transcript has not landed and still may.
    pub fn loading(&self) -> bool {
        self.view.is_some() && self.transcript.is_none() && !self.failed
    }

    /// Row `key`'s hover opacity, when it is a prompt or a reply.
    pub fn hover(&self, key: &str) -> Option<&rune::Live<f32>> {
        self.hovers.get(key)
    }

    /// The diff an open card draws under `key` (nothing when no card holds it open).
    pub fn diff(&self, key: &str) -> &rune_kit::diff::DiffState {
        self.diffs.get(key)
    }

    /// The id of the diff kept under `key`, which changes whenever its state is read afresh.
    pub fn diff_id(&self, key: &str) -> u64 {
        self.diffs.id(key)
    }

    pub fn diff_mut(&mut self, key: &str) -> &mut rune_kit::diff::DiffState {
        self.diffs.get_mut(key)
    }

    /// Whether the rows were built with a turn running in the session.
    pub fn running(&self) -> bool {
        self.running
    }

    /// Whether the rows were built with the running turn's opening prompt not in the file yet.
    pub fn turn_opening(&self) -> bool {
        self.opening
    }

    pub fn tables(&self) -> std::rc::Rc<Tables> {
        std::rc::Rc::clone(&self.tables)
    }

    /// Finds a decoded snapshot image id and source for a local file path, preferring the clicked `(row, block)`.
    pub fn image_for_path(&self, target: &std::path::Path, home: Option<&str>, at: Option<(&str, usize)>) -> Option<(u64, ImageSource)> {
        self.pictures.image_for_path(target, home, at, &self.images)
    }

    /// The mode changed: it sets every part afresh, so the reader's choices go. A reader scrolled up keeps the row at the
    /// top of the view where it is; one at the bottom stays there.
    pub(crate) fn mode_changed(&mut self) {
        self.folds.reset();
        if self.scroll.at_bottom() || self.land.is_some() {
            return;
        }
        self.land = self.here();
    }

    /// The row at the top of the view, as a landing that puts it back there.
    fn here(&self) -> Option<Land> {
        let (place, view) = (self.place()?, self.scroll.viewport()?);
        let row = self.rows.get(place.row)?;
        Some(Land::Keep { key: row.key.clone(), turn: row.turn, at: place.y - view[1] })
    }

    /// Saves where the closing view is scrolled: its top row, or nothing at the bottom. A rewound branch's rows are not
    /// the session's, and a view whose top row has not reported its layout keeps what was saved before: until then the
    /// scroll's bottom is the last view's, as Rune reports where a landing left the view only on the next frame.
    fn remember_scroll(&mut self) {
        let Some(session) = self.session.clone().filter(|_| !self.branched && self.land.is_none()) else { return };
        let Some(land) = self.here() else { return };
        self.memory.save(&session, (!self.scroll.at_bottom()).then_some(land));
    }

    /// A new view of `session` (of a rewound branch when `branched`); the view it replaces, if any, to close.
    fn opening(&mut self, view: u64, session: SessionId, branched: bool) -> Option<u64> {
        let old = self.closing();
        self.view = Some(view);
        self.session = Some(session);
        self.branched = branched;
        old
    }

    /// The window stops showing the transcript: its view, to close, and everything it held goes but the scroll's mirror
    /// of Rune's reports, the image cache and the counters that name content (turn revisions, the diffs' ids): a row's
    /// memo is keyed by its turn key and revision, and a keyless turn's key (`#{i}`) recurs in the next view.
    fn closing(&mut self) -> Option<u64> {
        self.remember_scroll();
        let memory = std::mem::take(&mut self.memory);
        let scroll = std::mem::take(&mut self.scroll);
        let mut images = std::mem::take(&mut self.images);
        images.clear();
        let mut diffs = std::mem::take(&mut self.diffs);
        diffs.clear();
        let (version, estimates_version) = (self.version + 1, self.estimates_version + 1);
        let (next_rev, landing) = (self.next_rev, self.landing);
        let old = self.view.take();
        *self =
            TranscriptView { version, estimates_version, next_rev, landing, scroll, images, diffs, memory, ..TranscriptView::default() };
        old
    }

    /// The backend's answer to `view`; dropped unless it is the live one. True when it landed. A reconnect answers a view
    /// already open again, which stays where the reader is.
    fn opened(&mut self, view: u64, transcript: Transcript) -> bool {
        if self.view != Some(view) || self.session.as_ref() != Some(&transcript.session) {
            return false;
        }
        let land = match (self.landed, self.scroll.at_bottom()) {
            (true, false) => self.here(),
            (true, true) => Some(Land::Bottom),
            (false, _) if self.branched => Some(Land::Bottom),
            (false, _) => Some(self.session.as_ref().and_then(|s| self.memory.get(s)).unwrap_or(Land::Newest)),
        };
        self.keys = row_keys(&transcript.turns);
        self.revs = transcript.turns.iter().map(|turn| TurnRev::next(&mut self.next_rev, turn)).collect();
        self.parts.renamed(&transcript.turns);
        self.pictures.saw(&transcript.turns);
        self.transcript = Some(transcript);
        self.land = self.land.take().or(land);
        true
    }

    /// The backend could not open `view`; true when it is the live one.
    fn open_failed(&mut self, view: u64) -> bool {
        let live = self.view == Some(view);
        self.failed |= live;
        live
    }

    /// A delta for `view`, folded in when it is the live one. True when it landed.
    fn delta(&mut self, view: u64, delta: TranscriptDelta) -> bool {
        if self.view != Some(view) {
            return false;
        }
        let Some(t) = self.transcript.as_mut() else { return false };
        let changed = t.apply(delta);
        let len = t.turns.len();
        self.keys = row_keys(&t.turns);
        self.revs.resize(len, TurnRev::default());
        self.parts.truncate(len);
        self.parts.renamed(&t.turns);
        self.pictures.saw(&t.turns);
        for at in changed {
            if let (Some(turn), Some(slot)) = (t.turns.get(at), self.revs.get_mut(at)) {
                *slot = TurnRev::next(&mut self.next_rev, turn);
            }
        }
        true
    }

    /// Moves find's active match by `step`: only the rows of the turn it leaves and the one it lands on draw differently,
    /// so only they are built again. True when it moved.
    pub(crate) fn move_find(&mut self, mode: &Mode, step: impl FnOnce(&mut Search) -> bool) -> bool {
        let was = self.search.active_hit().map(|h| h.turn);
        if !step(&mut self.search) {
            return false;
        }
        let now = self.search.active_hit().map(|h| h.turn);
        let keys = &self.keys;
        self.folds.reveal(self.search.reveal(|at| keys.get(at).cloned()));
        let Some(t) = &self.transcript else { return true };
        let mut changed = false;
        for row in self.rows.iter_mut().filter(|r| [was, now].contains(&Some(r.turn))) {
            let (Some(turn), Some(rev)) = (t.turns.get(row.turn), self.revs.get(row.turn)) else { continue };
            let found = self.search.found(row.turn);
            changed |= rows::refind(row, turn, rev.n, found, &self.folds, mode, self.parts.get(row.turn));
        }
        if changed {
            self.version += 1;
        }
        self.place_ruler();
        self.keep_diffs();
        self.diffs.select(self.found_line());
        true
    }

    /// Rows again from the turns under `sources` and the folds; the version bumps only when they differ, so a change
    /// elsewhere in the list or the meta leaves the virtual list alone. The turn-scoped image keys not yet asked for.
    fn rebuild(&mut self, sources: &Sources<'_>) -> BTreeSet<TurnImageKey> {
        let mut wanted = BTreeSet::new();
        (self.running, self.opening) = (sources.running, sources.opening);
        self.carry_folds();
        let Some(t) = &self.transcript else {
            if !self.rows.is_empty() {
                self.version += 1;
                self.estimates_version += 1;
            }
            (self.kept, self.marks, self.rows, self.ruler) = Default::default();
            self.place_lane(sources.mode);
            return wanted;
        };
        self.kept = sources.mode.kept(&t.turns);
        let input = MarkInput {
            all: &t.turns,
            visible: &self.kept,
            derived: sources.derived,
            bookmarks: sources.bookmarks,
            lineage: sources.lineage,
        };
        self.marks = marks::collect_marks(input);
        for &at in &self.kept {
            if let (Some(turn), Some(rev)) = (t.turns.get(at), self.revs.get(at)) {
                self.parts.refresh(at, rev.n, turn, &mut self.images);
            }
        }
        let mut reads = Reads { session: &t.session, cwd: sources.cwd, read: sources.pictures, wanted: &mut wanted };
        let mut shots = HashMap::new();
        for (&at, named) in self.kept.iter().filter_map(|at| Some((at, &self.parts.get(*at)?.named))).filter(|(_, n)| !n.is_empty()) {
            let row = self.keys.get(at).map_or("", String::as_str);
            let list = named.iter().map(|(b, n)| (*b, self.pictures.shots((row, *b), n, &mut reads, &mut self.images))).collect();
            shots.insert(at, list);
        }
        match sources.find {
            Some(q) => {
                let content = (self.next_rev, self.parts.names_rev());
                let read = found::Reader { revs: &self.revs, parts: &self.parts };
                self.search.run(q, &t.turns, &self.kept, content, sources.mode, read);
            }
            None => self.search.clear(),
        }
        let keys = &self.keys;
        self.folds.reveal(self.search.reveal(|at| keys.get(at).cloned()));
        let search = &self.search;
        let found = |at: usize| search.found(at);
        // Only the file's last turn can be the running turn's reply: one that ends in a prompt has saved none yet, and
        // one before the running turn's opening prompt is the ended turn's.
        let last_reply = t.turns.len().checked_sub(1).filter(|&at| matches!(t.turns[at].kind, TurnKind::Assistant { .. }));
        let pending = last_reply.filter(|_| sources.running && !sources.opening);
        let input = RowInput {
            mode: sources.mode,
            marks: &self.marks,
            kept: &self.kept,
            chip: sources.chip,
            clock: sources.clock,
            parts: &self.parts,
            images: &self.images,
            found: &found,
            shots: &shots,
            pending,
            from_parent: t.provider.is_some_and(Provider::forks_read_parent),
            orphan_of: sources
                .lineage
                .filter(|l| l.fork_boundary.is_none() && t.provider.is_some_and(Provider::forks_read_parent))
                .and_then(|l| l.forked_from.as_ref()),
            continued: self.tail.extends.as_ref().map(|e| e.key.as_str()),
        };
        let rows = rows::build(&t.turns, &self.keys, &self.revs, &self.folds, &input);
        if rows != self.rows {
            self.rows = rows;
            self.version += 1;
            self.estimates_version += 1;
        }
        self.hovers.refresh(&self.rows, &t.turns);
        self.place_ruler();
        self.place_lane(sources.mode);
        self.keep_diffs();
        self.diffs.select(self.found_line());
        wanted
    }
}
