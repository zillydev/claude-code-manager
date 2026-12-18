//! The diffs open cards draw, settled or live: one `DiffState` per drawn diff (an edit's input, each file a shell
//! command changed), kept by its element key while its card's part stays open and its patch unchanged, since `DiffView`
//! reads and writes its state through the window's. Each state is read from the patch the card model made, so what
//! draws is the card's; a live card keys its diff as its settled card will, so the file taking it over keeps its state.
//! `DiffView` paints no ranges in its lines, so find's active match in a diff line selects that line.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use rune_kit::diff::{DiffState, LineRange, LineRef, Side, parse};

use super::TranscriptView;
use super::folds::Part;
use super::live::LiveRow;
use super::parts::CardRef;
use super::rows::{Row, RowKind, Slot};
use crate::transcript::cards::{DiffRow, Field, Hunks, Input, LineKind};
use crate::transcript::find;

struct Kept {
    /// The revision of the row (or live blocks) it was read at, and its patch's hash, which carries it across revisions.
    rev: u64,
    sum: u64,
    /// Unique among the window's states, ever: `DiffView` memoises rows by their key in the diff alone (`df0.n1`),
    /// so the view joins this to each row's version, or one diff's row would show another's.
    id: u64,
    state: DiffState,
}

#[derive(Default)]
pub struct Diffs {
    states: HashMap<String, Kept>,
    seen: HashSet<String>,
    next: u64,
    /// The line find selected last: which state (key and id) and the range, so a selection the reader made stays.
    found: Option<(String, u64, LineRange)>,
}

thread_local! {
    /// What a diff no card holds open reads as: nothing.
    static EMPTY: &'static DiffState = Box::leak(Box::default());
}

impl Diffs {
    /// A rebuild starts: diffs it does not `keep` go when it `ends`.
    pub fn begin(&mut self) {
        self.seen.clear();
    }

    /// The diff keyed `key` of `hunks` at revision `rev`, read again only when its patch changed. A diff with no lines
    /// draws as its heading alone, with no view to keep; the first kept under a key in a rebuild is the one it draws.
    pub fn keep(&mut self, key: String, rev: u64, hunks: &Hunks) {
        if hunks.lines.is_empty() || self.seen.contains(&key) {
            return;
        }
        let sum = || {
            let mut h = DefaultHasher::new();
            hunks.patch.hash(&mut h);
            h.finish()
        };
        match self.states.get_mut(&key) {
            Some(k) if k.rev == rev => {}
            Some(k) if k.sum == sum() => k.rev = rev,
            _ => {
                self.next += 1;
                let kept = Kept { rev, sum: sum(), id: self.next, state: DiffState::new(parse(&hunks.patch)) };
                self.states.insert(key.clone(), kept);
            }
        }
        self.seen.insert(key);
    }

    pub fn end(&mut self) {
        let seen = &self.seen;
        self.states.retain(|k, _| seen.contains(k));
    }

    pub fn get(&self, key: &str) -> &DiffState {
        self.states.get(key).map_or_else(|| EMPTY.with(|e| *e), |k| &k.state)
    }

    /// The state's id (0 when none is kept under `key`).
    pub fn id(&self, key: &str) -> u64 {
        self.states.get(key).map_or(0, |k| k.id)
    }

    pub fn get_mut(&mut self, key: &str) -> &mut DiffState {
        &mut self.states.entry(key.to_owned()).or_insert_with(|| Kept { rev: 0, sum: 0, id: 0, state: DiffState::default() }).state
    }

    /// Drops every state but keeps the id counter, so a diff read after it never shares an earlier one's row memos.
    pub fn clear(&mut self) {
        self.states.clear();
        self.seen.clear();
        self.found = None;
    }

    /// Selects find's line in its diff (again only when it moved or its state was read afresh), and clears the line it
    /// selected before while that is still the selection; any other selection is the reader's and stays.
    pub fn select(&mut self, found: Option<FoundLine>) {
        let want = found.map(|f| {
            let id = self.id(&f.key);
            (f.key, id, LineRange::line(0, f.line))
        });
        if want == self.found {
            return;
        }
        if let Some((key, id, range)) = self.found.take()
            && let Some(kept) = self.states.get_mut(&key).filter(|k| k.id == id && k.state.selection() == Some(range))
        {
            kept.state.set_selection(None);
        }
        if let Some((key, _, range)) = &want
            && let Some(kept) = self.states.get_mut(key)
        {
            kept.state.set_selection(Some(*range));
        }
        self.found = want;
    }
}

/// Find's active match on a line of a diff a card draws.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundLine {
    /// The row's key, and the diff's element key in it.
    pub row: String,
    pub key: String,
    pub line: LineRef,
    /// The line's row key in the view: rune-kit keys an unchanged line by its old number, an added one by its new.
    pub row_key: String,
    /// The rows above it under the diff's header: lines, and folded rows.
    pub lines_above: usize,
    pub gaps_above: usize,
    /// The part that holds the diff.
    pub part: Part,
}

impl TranscriptView {
    /// A `DiffState` for every diff an open card draws, and none for the rest. Settled rows go first: until the tail is
    /// built again, a block the file just took over is in both.
    pub(super) fn keep_diffs(&mut self) {
        self.diffs.begin();
        for row in &self.rows {
            let rev = self.revs.get(row.turn).map_or(0, |r| r.n);
            for (key, hunks) in open_diffs(row) {
                self.diffs.keep(key, rev, hunks);
            }
        }
        for row in &self.tail.rows {
            for (key, hunks) in open_diffs(row) {
                self.diffs.keep(key, row.rev, hunks);
            }
        }
        if let Some(e) = &self.tail.extends {
            for (key, hunks) in diffs_in(&e.key, &e.cards, &e.open) {
                self.diffs.keep(key, e.rev, hunks);
            }
        }
        self.diffs.end();
    }

    /// Where find's active match is when it is on a line of a diff an open card draws.
    pub fn found_line(&self) -> Option<FoundLine> {
        let hit = self.search.active_hit()?;
        let seg = self.search.seg(hit)?;
        let (find::Field::Card(field), Some(block)) = (seg.id.field, seg.id.block) else { return None };
        let row = self.rows.iter().find(|r| r.turn == hit.turn && matches!(r.kind, RowKind::Turn(_)))?;
        let RowKind::Turn(tr) = &row.kind else { return None };
        let card = tr.card(block)?;
        let start = hit.at.ranges.first()?.start;
        let placed = card.diff_rows(field)?.into_iter().find(|p| p.range.contains(&start) || p.range.end == start)?;
        let DiffRow::Line(i) = placed.row else { return None };
        let (key, hunks, part) = match (field, &card.input, &card.changes) {
            (Field::Input, Input::Diff(d), _) => (diff_key(&row.key, block), &d.hunks, Part::Input),
            (Field::Changes, _, Some(c)) => (changes_key(&row.key, block, placed.file), &c.files.get(placed.file)?.hunks, Part::Changes),
            _ => return None,
        };
        let l = hunks.lines.get(i)?;
        let (line, row_key) = match l.kind {
            LineKind::Removed => (LineRef::new(Side::Old, l.old?), format!("df0.o{}", l.old?)),
            LineKind::Added => (LineRef::new(Side::New, l.new?), format!("df0.n{}", l.new?)),
            LineKind::Context => (LineRef::new(Side::New, l.new?), format!("df0.c{}", l.old?)),
        };
        let gaps_above = hunks.row_of(i) - i;
        Some(FoundLine { row: row.key.clone(), key, line, row_key, lines_above: i, gaps_above, part })
    }
}

/// Each diff row `row` draws, by its element key: an open card's edit, and each file its open changes hold.
pub fn open_diffs(row: &Row) -> Vec<(String, &Hunks)> {
    match &row.kind {
        RowKind::Turn(tr) => diffs_in(&row.key, &tr.cards, &tr.open),
        RowKind::Live(LiveRow::Reply { cards, open, .. }) => diffs_in(&row.key, cards, open),
        _ => Vec::new(),
    }
}

/// The diffs `cards` draw in row `row` with `open` parts open, by their element keys.
fn diffs_in<'a>(row: &str, cards: &'a [(usize, CardRef)], open: &[Slot]) -> Vec<(String, &'a Hunks)> {
    let is_open = |b: usize, part: Part| open.contains(&(Some(b), part));
    let mut out = Vec::new();
    for (b, card) in cards {
        if is_open(*b, Part::Input)
            && let Input::Diff(d) = &card.input
        {
            out.push((diff_key(row, *b), &d.hunks));
        }
        if let Some(ch) = card.changes.as_ref().filter(|_| is_open(*b, Part::Changes)) {
            out.extend(ch.files.iter().enumerate().map(|(i, f)| (changes_key(row, *b, i), &f.hunks)));
        }
    }
    out
}

/// The element key of the diff block `block` of row `row` draws as its input.
pub fn diff_key(row: &str, block: usize) -> String {
    format!("diff:{row}:{block}")
}

/// The element key of the diff of file `file` among block `block`'s changes.
pub fn changes_key(row: &str, block: usize, file: usize) -> String {
    format!("changes:{row}:{block}:{file}")
}

#[cfg(test)]
mod tests {
    use rune_kit::diff::{LineRange, LineRef, Side};

    use super::{Diffs, FoundLine, Part};
    use crate::transcript::cards::{Input, Names, card};

    fn found(line: u32) -> FoundLine {
        let line = LineRef::new(Side::New, line);
        FoundLine { row: "turn:a".into(), key: "k".into(), line, row_key: String::new(), lines_above: 0, gaps_above: 0, part: Part::Input }
    }

    /// A rebuild selects find's line and clears only the line find selected: a line the reader selected stays.
    #[test]
    fn find_selects_its_own_line_and_leaves_the_readers_selection_alone() {
        let input = r#"{"file_path":"/a.rs","old_string":"a\nb\nc\n","new_string":"a\nB\nc\n"}"#;
        let Input::Diff(d) = card("Edit", input, "", None, None, &Names::default()).input else { panic!("not a diff") };
        let mut diffs = Diffs::default();
        diffs.keep("k".into(), 1, &d.hunks);
        let mine = Some(LineRange::line(0, LineRef::new(Side::New, 1)));
        diffs.get_mut("k").set_selection(mine);
        diffs.select(None);
        assert_eq!(diffs.get("k").selection(), mine, "a rebuild with find closed keeps the reader's line");

        diffs.select(Some(found(3)));
        assert_eq!(diffs.get("k").selection(), Some(LineRange::line(0, LineRef::new(Side::New, 3))), "find's line");
        diffs.select(Some(found(3)));
        diffs.get_mut("k").set_selection(mine);
        diffs.select(Some(found(3)));
        assert_eq!(diffs.get("k").selection(), mine, "the reader's pick over find's stays while find stays put");
        diffs.select(None);
        assert_eq!(diffs.get("k").selection(), mine, "find closing clears only its own line");

        diffs.select(Some(found(2)));
        diffs.select(None);
        assert_eq!(diffs.get("k").selection(), None, "find's own line goes with it");
    }

    /// A live card's diff and its settled card's share a key at different revisions: the state, and the reader's
    /// selection in it, carry over while the patch is the same, and a changed patch is read afresh.
    #[test]
    fn a_diff_is_read_again_only_when_its_patch_changes() {
        let edit = |new: &str| {
            let input = format!(r#"{{"file_path":"/a.rs","old_string":"a\nb\n","new_string":"a\n{new}\n"}}"#);
            let Input::Diff(d) = card("Edit", &input, "", None, None, &Names::default()).input else { panic!("not a diff") };
            d.hunks
        };
        let (b, c) = (edit("B"), edit("C"));
        let mut diffs = Diffs::default();
        diffs.begin();
        diffs.keep("k".into(), 7, &b);
        let (id, mine) = (diffs.id("k"), Some(LineRange::line(0, LineRef::new(Side::New, 2))));
        diffs.get_mut("k").set_selection(mine);
        diffs.begin();
        diffs.keep("k".into(), 9, &b);
        assert_eq!((diffs.id("k"), diffs.get("k").selection()), (id, mine), "a new revision of the same patch keeps the state");
        diffs.keep("k".into(), 10, &c);
        assert_eq!(diffs.id("k"), id, "a rebuild keeps the first diff kept under a key");
        diffs.begin();
        diffs.keep("k".into(), 11, &c);
        assert_ne!(diffs.id("k"), id, "a changed patch is read afresh");
    }
}
