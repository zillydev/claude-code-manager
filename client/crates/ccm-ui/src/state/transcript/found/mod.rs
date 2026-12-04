//! In-session find over the open transcript: the bar's matcher run over every piece of text the drawn rows show
//! (`segs`), the matches in document order, which one is active, and what find holds open to show it. A turn's pieces
//! are read once per content revision, mode and tools toggle, so a new query only runs the matcher.
//!
//! - The count and the active match never depend on the scroll: pieces come from the turns, not from mounted rows.
//! - Stepping wraps both ways.
//! - The active match's body opens (and its clamp lifts) unless the reader closed it while the match was on its row;
//!   that holds until the active match moves to another row.

mod segs;

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use ccm_domain::appearance::Mode;
use ccm_domain::backend::transcript::Turn;
use ccm_domain::find::matcher::{AtTurn, Matcher, active_index_after_search};
use ccm_domain::rows::covers;

use super::folds::FoldKey;
use super::parts::Parts;
use super::rows::TurnRev;
use crate::transcript::find::{Match, SegId};

pub use segs::{Seg, segments};

/// The bar's query as a search runs it.
#[derive(Clone, Copy)]
pub struct Query<'a> {
    pub matcher: &'a Matcher,
    pub tools: bool,
    /// Bumps with each new query or toggle, whose first match becomes the active one.
    pub rev: u64,
    /// A global-find hit's message, whose turn's first match (else the next, else the last) the search starts at.
    pub start: Option<&'a str>,
}

/// One match: its turn, the piece among the turn's, and where it is in what that piece draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub turn: usize,
    pub seg: usize,
    pub at: Match,
}

impl AtTurn for Hit {
    fn turn(&self) -> usize {
        self.turn
    }
}

/// A row's matches in one piece, for its builder to paint.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Found {
    pub seg: SegId,
    pub matches: Vec<Match>,
    /// Which of `matches` is find's active one.
    pub active: Option<usize>,
}

/// What a search was run on: the query's revision, the transcript's content, the mode.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Ran {
    query: u64,
    content: (u64, u64),
    mode: &'static str,
}

/// What a turn's pieces were read under: its content revision, the session's names, the mode and the tools toggle.
type ReadAs = (u64, u64, &'static str, bool);

#[derive(Default)]
pub struct Search {
    /// Each turn's pieces, by turn, with what they were read under.
    segs: HashMap<usize, (ReadAs, Arc<Vec<Seg>>)>,
    hits: Vec<Hit>,
    active: usize,
    ran: Option<Ran>,
    /// Folds the reader closed while find held them open, and the row the active match was on then.
    kept_closed: BTreeSet<FoldKey>,
    kept_row: Option<String>,
}

impl Search {
    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }

    /// The active match's index, while there are matches.
    pub fn active(&self) -> Option<usize> {
        (!self.hits.is_empty()).then_some(self.active)
    }

    pub fn active_hit(&self) -> Option<&Hit> {
        self.hits.get(self.active)
    }

    /// The piece hit `h` is in.
    pub fn seg(&self, h: &Hit) -> Option<&Seg> {
        self.segs.get(&h.turn)?.1.get(h.seg)
    }

    /// Runs `q` over the `kept` turns that draw when it, the content or the mode changed since the last run; a start
    /// message places the active match, a new query starts at its first, anything else keeps the active one's place.
    /// True when it ran.
    pub fn run(
        &mut self,
        q: Query<'_>,
        turns: &[Turn],
        kept: &[usize],
        content: (u64, u64),
        mode: &'static Mode,
        read: Reader<'_>,
    ) -> bool {
        let ran = Ran { query: q.rev, content, mode: mode.id };
        if self.ran == Some(ran) {
            return false;
        }
        let fresh = self.ran.is_none_or(|r| r.query != q.rev);
        self.ran = Some(ran);
        self.hits.clear();
        for &at in kept {
            let Some(turn) = turns.get(at) else { continue };
            if !mode.turn_draws(turn, |_| false) {
                continue;
            }
            let key = (read.revs.get(at).map_or(0, |r| r.n), content.1, mode.id, q.tools);
            let segs = match self.segs.get(&at) {
                Some((k, segs)) if *k == key => Arc::clone(segs),
                _ => {
                    let segs = Arc::new(segments(turn, mode, read.parts.get(at), q.tools));
                    self.segs.insert(at, (key, Arc::clone(&segs)));
                    segs
                }
            };
            for (i, seg) in segs.iter().enumerate() {
                self.hits.extend(seg.text.find(q.matcher).into_iter().map(|m| Hit { turn: at, seg: i, at: m }));
            }
        }
        let start = q.start.and_then(|m| turns.iter().position(|t| covers(t, m)));
        self.active = active_index_after_search(self.active, &self.hits, fresh, start);
        true
    }

    /// The bar closed: no matches, nothing held open or kept closed.
    pub fn clear(&mut self) {
        self.hits.clear();
        self.active = 0;
        self.ran = None;
        self.kept_closed.clear();
        self.kept_row = None;
    }

    /// Steps the active match forward or back, wrapping; false with no matches.
    pub fn step(&mut self, forward: bool) -> bool {
        let n = self.hits.len();
        if n == 0 {
            return false;
        }
        self.active = if forward { (self.active + 1) % n } else { (self.active + n - 1) % n };
        true
    }

    /// Makes match `at` (clamped) the active one.
    pub fn go(&mut self, at: usize) -> bool {
        if self.hits.is_empty() {
            return false;
        }
        self.active = at.min(self.hits.len() - 1);
        true
    }

    /// The folds the active match's piece needs open, in the row keyed `row` (by turn), less the ones the reader closed
    /// while the match was on that row.
    pub fn reveal(&mut self, row: impl Fn(usize) -> Option<String>) -> BTreeSet<FoldKey> {
        let Some(hit) = self.hits.get(self.active) else { return BTreeSet::new() };
        let Some(id) = row(hit.turn) else { return BTreeSet::new() };
        if self.kept_row.as_ref().is_some_and(|r| *r != id) {
            self.kept_closed.clear();
            self.kept_row = None;
        }
        let Some(seg) = self.seg(hit) else { return BTreeSet::new() };
        let keys = seg.reveal.iter().map(|&part| FoldKey::new(&id, seg.id.block, part));
        keys.filter(|k| !self.kept_closed.contains(k)).collect()
    }

    /// The reader closed `key` while find held it open: it stays closed until the active match leaves its row.
    pub fn keep_closed(&mut self, key: FoldKey) {
        self.kept_row = Some(key.turn.clone());
        self.kept_closed.insert(key);
    }

    /// Each piece of turn `at` with a match, its matches and the active one among them.
    pub fn found(&self, at: usize) -> Vec<Found> {
        let from = self.hits.partition_point(|h| h.turn < at);
        let mut out: Vec<Found> = Vec::new();
        for (i, h) in self.hits.iter().enumerate().skip(from).take_while(|(_, h)| h.turn == at) {
            let Some(seg) = self.seg(h) else { continue };
            let active = (i == self.active).then_some(());
            match out.last_mut().filter(|f| f.seg == seg.id) {
                Some(f) => {
                    f.active = f.active.or(active.map(|()| f.matches.len()));
                    f.matches.push(h.at.clone());
                }
                None => out.push(Found { seg: seg.id, matches: vec![h.at.clone()], active: active.map(|()| 0) }),
            }
        }
        out
    }
}

/// How the search reads a turn: its content revision and its cards.
pub struct Reader<'a> {
    pub revs: &'a [TurnRev],
    pub parts: &'a Parts,
}
