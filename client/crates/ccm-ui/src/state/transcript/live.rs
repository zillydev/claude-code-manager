//! The transcript's live tail: what the shown session's host streams or was sent and the file does not hold yet, as
//! rows after the settled ones (`LiveTurn::view` joins the two, so nothing draws twice). A live prompt is keyed as its
//! settled row will be (`turn:<prompt id>`, Agy's by the file's uuid once named), so it never remounts; a reply that
//! continues the file's last turn draws inside that turn's row, or as that row under its key when the turn draws none
//! yet (real thinking alone); a delta changes only its row's revision, never the
//! settled rows, and the list's version moves only when the tail's keys do. The mode chooses a reply's blocks as it
//! does a settled reply's, and a reply with none drawn yet (real thinking alone) has no row, so no head.
//!
//! A live block's folds are keyed where the file will hold it: its turn's id and its index in that turn (a block
//! continuing the last reply counts on from that reply's blocks), so a ∴ line or card opened while it streams stays
//! open once settled. A reply keyed by its message until its first block settles carries its folds to its uuid. Its
//! calls' cards are read here, so an open diff keeps its state under the key its settled card will draw it by.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use ccm_core::store::tool_summary;
use ccm_domain::appearance::Mode;
use ccm_domain::backend::chat::{BlockKind, PromptId};
use ccm_domain::backend::transcript::{Block, ToolResult, Turn, TurnKind};
use ccm_domain::machines::host::{LiveBlock, LiveTurn, PromptItem, ViewItem};

use super::folds::CallFold;
use super::parts::CardRef;
use super::rows::{
    Row, RowKind, Shape, Slot, above_last, block_slots, chosen, continuation_times, continue_row, drawn_blocks, gap, in_turn_times,
};
use super::{Images, Part, Thumb, TranscriptView};
use crate::transcript::cards::{Names, card};

/// A live row's content.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LiveRow {
    /// Prompts the CLI took together, as the file will write them in one line, and their images.
    Prompt { text: String, thumbs: Vec<Thumb> },
    /// A reply's blocks so far, the index in its turn the first of them will settle at, and (by that index on) the
    /// parts of them that draw open or lifted, each drawn call's card, and in-turn timestamps.
    Reply {
        blocks: Vec<LivePiece>,
        base: usize,
        open: Vec<Slot>,
        lifted: Vec<Slot>,
        cards: Vec<(usize, CardRef)>,
        block_times: Vec<(usize, String)>,
    },
    /// A local slash command's printed output with no prompt of its own in the tail, and whether the reader lifted it.
    Output { text: String, lifted: Vec<Slot> },
    /// A local slash command and what it printed, as the file's command row draws them (one row, `› /cmd` over `⎿`),
    /// and whether the reader lifted its clamped output.
    Command { command: String, output: String, lifted: Vec<Slot> },
    /// `⎿ Stopped by you` under a reply a Stop cut, until the file says so.
    Stopped,
}

impl LiveRow {
    fn shape(&self) -> Shape {
        match self {
            LiveRow::Reply { .. } => Shape::Reply,
            LiveRow::Stopped => Shape::Interrupted,
            LiveRow::Prompt { .. } | LiveRow::Output { .. } | LiveRow::Command { .. } => Shape::Other,
        }
    }
}

/// One live block as its row draws it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LivePiece {
    pub kind: BlockKind,
    /// Text, thinking, or a tool call's input JSON so far.
    pub text: String,
    pub tool: Option<String>,
    pub tool_id: Option<String>,
    pub thumbs: Vec<Thumb>,
    settles_each: bool,
    /// The model writing it and the effort it answers at, which the reply's head names.
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Its `BlockStop` arrived.
    pub done: bool,
    /// Local arrival timestamp for `BlockStart`, when known.
    pub at_ms: Option<i64>,
}

impl LivePiece {
    fn of(b: &LiveBlock) -> LivePiece {
        let (tool, tool_id, model, effort) = (b.tool_name.clone(), b.tool_id.clone(), b.model.clone(), b.effort.clone());
        LivePiece {
            kind: b.kind,
            text: b.text.clone(),
            tool,
            tool_id,
            model,
            effort,
            thumbs: Vec::new(),
            settles_each: b.settles_each,
            done: b.done,
            at_ms: b.at_ms,
        }
    }

    /// The block as the transcript holds it once settled: thinking with no text is real thinking, which no mode draws.
    pub fn block(&self) -> Block {
        match self.kind {
            BlockKind::Text => Block::Text { text: self.text.clone() },
            BlockKind::Thinking => Block::thinking(self.text.clone()),
            BlockKind::ToolUse => {
                let name = self.tool.clone().unwrap_or_default();
                // Codex sends whole web requests, including a placeholder while the action is pending.
                let summary = if self.done || name == "web__run" { tool_summary(&name, &self.text) } else { String::new() };
                let id = self.tool_id.clone().unwrap_or_default();
                Block::ToolCall { id, name, input_json: self.text.clone(), summary, result: None, context_tokens: None }
            }
        }
    }
}

/// The blocks of `pieces` and the indexes `mode` draws of them, as a settled reply's (`rows::drawn_blocks`).
pub fn drawn(mode: &Mode, pieces: &[LivePiece]) -> (Vec<Block>, Vec<usize>) {
    let blocks: Vec<Block> = pieces.iter().map(LivePiece::block).collect();
    let drawn = drawn_blocks(mode, None, &blocks);
    (blocks, drawn)
}

/// Live blocks' foldable parts with whether the mode opens each, and their drawn calls' cards.
type Slots = (BTreeMap<Slot, bool>, Vec<(usize, CardRef)>);

/// The `Slots` of `pieces` (a turn's blocks from `base` on) as `mode` draws them, or `None` when it draws none.
fn slots(mode: &Mode, base: usize, pieces: &mut [LivePiece], live: &[&LiveBlock], cards: &mut Cards) -> Option<Slots> {
    let (blocks, at) = drawn(mode, pieces);
    let (mut slots, mut read) = (BTreeMap::new(), Vec::new());
    for (at, block) in at.iter().filter_map(|&at| Some((at, blocks.get(at)?))) {
        if let Block::ToolCall { id, name, input_json, summary, .. } = block {
            let result = live.get(at).and_then(|b| b.result.clone());
            let (card, thumbs) = cards.read(id, name, input_json, summary, result);
            if let Some(piece) = pieces.get_mut(at) {
                piece.thumbs = thumbs;
            }
            block_slots(mode, base + at, block, Some(&card), &mut slots);
            read.push((base + at, card));
        } else {
            block_slots(mode, base + at, block, None, &mut slots);
        }
    }
    (!at.is_empty()).then_some((slots, read))
}

/// A live call's card by its tool id, with the name, input and summary it was read from.
#[derive(Clone, Debug)]
struct Cached {
    from: [String; 3],
    result: Option<Arc<ToolResult>>,
    card: CardRef,
    images: Vec<u64>,
}
type Read = HashMap<String, Cached>;
/// A live prompt's image ids by its prompt id.
type Shown = HashMap<PromptId, Vec<u64>>;

/// The tail's cards as it is built, under the session's names as the settled cards read them: each read again only when
/// what it reads from moved, since rows compare cards by identity and a call that stopped streaming must leave its
/// row's revision alone while the blocks after it stream. A prompt's images are hashed once, not on every delta.
struct Cards<'n> {
    names: &'n Names,
    images: &'n mut Images,
    was: Read,
    now: Read,
    shown_was: Shown,
    shown: Shown,
}

impl Cards<'_> {
    fn prompt(&mut self, item: &PromptItem) -> Vec<Thumb> {
        let mut thumbs = Vec::new();
        for p in &item.prompts {
            let ids = match self.shown_was.remove(&p.prompt) {
                Some(ids) => ids,
                None => p.images.iter().map(|a| self.images.request(a)).collect(),
            };
            thumbs.extend(ids.iter().map(|id| self.images.thumb(*id)));
            self.shown.insert(p.prompt.clone(), ids);
        }
        thumbs
    }

    fn read(&mut self, id: &str, name: &str, input: &str, summary: &str, result: Option<Arc<ToolResult>>) -> (CardRef, Vec<Thumb>) {
        let from = [name, input, summary].map(str::to_owned);
        let cached = match self.was.remove(id) {
            Some(c) if c.from == from && c.result == result && self.names.still(&c.card.names) => c,
            _ => {
                let card = CardRef(Arc::new(card(name, input, summary, result.as_deref(), None, self.names)));
                let images = result.iter().flat_map(|r| &r.images).map(|a| self.images.request(a)).collect();
                Cached { from, result, card, images }
            }
        };
        let thumbs = cached.images.iter().map(|id| self.images.thumb(*id)).collect();
        let card = cached.card.clone();
        self.now.insert(id.to_owned(), cached);
        (card, thumbs)
    }
}

/// Blocks continuing the last settled reply: the row they draw in (its key and id), the index in its turn the first
/// of them will settle at, what they draw, the parts open or lifted and the calls' cards (by that index on), and the
/// revision they draw at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extension {
    pub key: String,
    pub id: String,
    pub base: usize,
    pub blocks: Vec<LivePiece>,
    pub open: Vec<Slot>,
    pub lifted: Vec<Slot>,
    pub cards: Vec<(usize, CardRef)>,
    pub block_times: Vec<(usize, String)>,
    pub rev: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Tail {
    pub(super) rows: Vec<Row>,
    /// Each row's reply message id, which keys a reply before its first block settles.
    messages: Vec<Option<String>>,
    pub(super) extends: Option<Extension>,
    cards: Read,
    shown: Shown,
    choices: HashMap<String, Vec<CallFold>>,
}

/// A row's key and content before revisions: the tail being built.
struct Built {
    key: String,
    /// The id its folds are keyed by: its settled turn's (`key` without `turn:`) once known.
    id: String,
    message: Option<String>,
    row: LiveRow,
    /// A reply's foldable parts and the mode's default for each, chosen against the folds once they are carried over.
    slots: BTreeMap<Slot, bool>,
}

impl Built {
    fn new(key: String, message: Option<String>, row: LiveRow) -> Built {
        let id = key.strip_prefix("turn:").unwrap_or(&key).to_owned();
        Built { key, id, message, row, slots: BTreeMap::new() }
    }
}

impl TranscriptView {
    /// Every row the list draws: the settled ones, then the live tail.
    pub fn count(&self) -> usize {
        self.rows.len() + self.tail.rows.len()
    }

    /// Row `at` of every row the list draws.
    pub fn entry(&self, at: usize) -> Option<&Row> {
        self.rows.get(at).or_else(|| self.tail.rows.get(at.checked_sub(self.rows.len())?))
    }

    pub fn live_rows(&self) -> &[Row] {
        &self.tail.rows
    }

    /// The live blocks drawn inside settled row `key`, if it continues there.
    pub fn extension(&self, key: &str) -> Option<&Extension> {
        self.tail.extends.as_ref().filter(|e| e.key == key)
    }

    /// The tail again from `live` over the transcript's turns as `mode` draws them, `stopped` when a Stop cut the last
    /// turn; true when what it draws changed.
    #[cfg(test)]
    pub(in crate::state) fn live(&mut self, live: Option<&LiveTurn>, stopped: bool, mode: &Mode) -> bool {
        self.live_with_clock(live, stopped, mode, &|_| String::new())
    }

    pub(in crate::state) fn live_with_clock(
        &mut self,
        live: Option<&LiveTurn>,
        stopped: bool,
        mode: &Mode,
        clock: &dyn Fn(Option<i64>) -> String,
    ) -> bool {
        let (was, shown_was) = (std::mem::take(&mut self.tail.cards), std::mem::take(&mut self.tail.shown));
        let (names, images) = (self.parts.names(), &mut self.images);
        let mut cache = Cards { names, images, was, now: HashMap::new(), shown_was, shown: HashMap::new() };
        let turns = self.transcript.as_ref().map_or(&[][..], |t| &t.turns);
        let items = live.map(|l| l.view(turns)).unwrap_or_default();
        let last = turns.len().checked_sub(1);
        let last_row = last.and_then(|last| self.rows.iter().rfind(|r| r.turn == last && is_turn(r)));
        let mut built = Vec::new();
        let mut extends: Option<(Extension, BTreeMap<Slot, bool>)> = None;
        // Whether the tail ends in a reply, or one continues the file's: a Stop that cut it says so, drawn or not.
        let (mut ends_in_reply, mut continued) = (false, false);
        for (at, item) in items.iter().enumerate() {
            match item {
                ViewItem::Turn(_) => {}
                ViewItem::Reply { continues, blocks } => {
                    let mut pieces: Vec<LivePiece> = blocks.iter().map(|b| LivePiece::of(b)).collect();
                    let held = last.filter(|_| *continues);
                    let base = match held.and_then(|t| turns.get(t)).map(|t| &t.kind) {
                        Some(TurnKind::Assistant { blocks, .. }) => blocks.len(),
                        _ => 0,
                    };
                    if let Some(r) = last_row.filter(|_| held.is_some()) {
                        continued = true;
                        extends = slots(mode, base, &mut pieces, blocks, &mut cache).map(|(slots, cards)| {
                            let (live_blocks, live_drawn) = drawn(mode, &pieces);
                            let live_times: Vec<Option<i64>> = pieces.iter().map(|p| p.at_ms).collect();
                            let block_times = match (&r.kind, held.and_then(|t| turns.get(t)).map(|t| &t.kind)) {
                                (RowKind::Turn(tr), Some(TurnKind::Assistant { blocks: settled, .. })) => {
                                    continuation_times(tr, settled, &live_blocks, &live_times, &live_drawn, base, clock)
                                }
                                _ => Vec::new(),
                            };
                            let (key, id) = (r.key.clone(), r.id.clone());
                            (Extension { key, id, base, blocks: pieces, cards, block_times, ..Extension::default() }, slots)
                        });
                        continue;
                    }
                    ends_in_reply = true;
                    let Some((slots, cards)) = slots(mode, base, &mut pieces, blocks, &mut cache) else { continue };
                    let (live_blocks, live_drawn) = drawn(mode, &pieces);
                    let live_times: Vec<Option<i64>> = pieces.iter().map(|p| p.at_ms).collect();
                    let head_time = live_drawn.first().and_then(|&i| live_times.get(i).copied().flatten()).map(|ms| clock(Some(ms)));
                    let block_times = in_turn_times(head_time.as_deref().unwrap_or(""), &live_blocks, &live_times, &live_drawn, clock)
                        .into_iter()
                        .map(|(i, t)| (base + i, t))
                        .collect();
                    let message = blocks.first().map(|b| b.message_id.clone());
                    // Continuing a turn that draws no row, it is already the row that turn will draw, so nothing remounts.
                    let id = held.and_then(|t| self.keys.get(t).cloned()).or_else(|| blocks.first().and_then(|b| b.uuid.clone()));
                    let key = match id {
                        Some(id) => format!("turn:{id}"),
                        None => format!("live:{}", message.as_deref().unwrap_or_default()),
                    };
                    let row = LiveRow::Reply { blocks: pieces, base, open: Vec::new(), lifted: Vec::new(), cards, block_times };
                    built.push(Built { slots, ..Built::new(key, message, row) });
                }
                ViewItem::Prompt(item) => {
                    let settled = item.prompts.last().and_then(|p| p.settled_as.as_deref());
                    let key = format!("turn:{}", settled.or(item.uuid()).unwrap_or_default());
                    built.push(Built::new(key, None, LiveRow::Prompt { text: item.text(), thumbs: cache.prompt(item) }));
                }
                ViewItem::Output(o) => match built.last_mut() {
                    // The command it printed for: the file writes both as one row, under the prompt's key.
                    Some(Built { row: LiveRow::Prompt { text, .. }, .. }) if !ends_in_reply => {
                        let command = std::mem::take(text);
                        if let Some(last) = built.last_mut() {
                            last.row = LiveRow::Command { command, output: o.text.clone(), lifted: Vec::new() };
                            last.slots.insert((None, Part::Body), true);
                        }
                    }
                    _ => {
                        let key = format!("live:out:{}", o.uuid.clone().unwrap_or_else(|| at.to_string()));
                        let mut b = Built::new(key, None, LiveRow::Output { text: o.text.clone(), lifted: Vec::new() });
                        b.slots.insert((None, Part::Body), true);
                        built.push(b);
                    }
                },
            }
            if matches!(item, ViewItem::Prompt(_) | ViewItem::Output(_)) {
                ends_in_reply = false;
            }
        }
        if stopped && (ends_in_reply || continued) {
            built.push(Built::new("live:stopped".into(), None, LiveRow::Stopped));
        }
        let (cards, shown) = (cache.now, cache.shown);
        self.hand_over(&built);
        for b in &built {
            if let LiveRow::Reply { blocks, base, .. } = &b.row {
                self.restore_calls(&b.id, *base, blocks);
            }
        }
        if let Some((ext, _)) = &extends {
            self.restore_calls(&ext.id, ext.base, &ext.blocks);
        }
        for b in &mut built {
            match &mut b.row {
                LiveRow::Reply { open, lifted, .. } => (*open, *lifted) = chosen(&b.id, &b.slots, &self.folds),
                LiveRow::Command { lifted, .. } | LiveRow::Output { lifted, .. } => *lifted = chosen(&b.id, &b.slots, &self.folds).1,
                LiveRow::Prompt { .. } | LiveRow::Stopped => {}
            }
        }
        let extends = extends.map(|(e, slots)| {
            let (open, lifted) = chosen(&e.id, &slots, &self.folds);
            Extension { open, lifted, ..e }
        });
        let extended = self.extend(extends);
        let keys_moved = built.len() != self.tail.rows.len() || built.iter().zip(&self.tail.rows).any(|(b, r)| b.key != r.key);
        let mut changed = keys_moved || extended;
        let mut rows = Vec::with_capacity(built.len());
        // Each row's gap is the one its settled row will take, so the file taking it over leaves its height alone.
        let mut above = above_last(&self.rows, self.transcript.as_ref().map_or(&[][..], |t| &t.turns), mode);
        for b in &built {
            let kind = RowKind::Live(b.row.clone());
            let gap = gap(&mut above, b.row.shape());
            let kept = self.tail.rows.iter().find(|r| r.key == b.key && r.kind == kind && r.gap == gap).map(|r| r.rev);
            changed |= kept.is_none();
            let rev = kept.unwrap_or_else(|| self.fresh_rev());
            rows.push(Row { key: b.key.clone(), id: b.id.clone(), turn: usize::MAX, kind, gap, rev, tables: false });
        }
        self.tail.messages = built.into_iter().map(|b| b.message).collect();
        self.tail.rows = rows;
        self.tail.cards = cards;
        self.tail.shown = shown;
        if keys_moved {
            self.version += 1;
            self.estimates_version += 1;
            self.lane_moved();
            self.ruler_moved();
        }
        if changed {
            self.keep_diffs();
        }
        changed
    }

    /// The blocks continuing the last settled reply; true when they changed.
    fn extend(&mut self, extends: Option<Extension>) -> bool {
        let same = match (&self.tail.extends, &extends) {
            (Some(was), Some(e)) => Extension { rev: was.rev, ..e.clone() } == *was,
            (None, None) => true,
            _ => false,
        };
        if !same {
            let was = self.tail.extends.as_ref().map(|e| e.key.clone());
            self.tail.extends = extends.map(|e| Extension { rev: self.fresh_rev(), ..e });
            let now = self.tail.extends.as_ref().map(|e| e.key.clone());
            if was != now {
                self.continue_rows(&[was, now]);
            }
        }
        !same
    }

    /// The rows keyed `keys` again with or without live blocks continuing them: a reply's footer waits below them.
    fn continue_rows(&mut self, keys: &[Option<String>]) {
        let now = self.tail.extends.as_ref().map(|e| e.key.as_str());
        let mut changed = false;
        for row in self.rows.iter_mut().filter(|r| keys.iter().flatten().any(|k| *k == r.key)) {
            let Some(rev) = self.revs.get(row.turn) else { continue };
            changed |= continue_row(row, rev.n, now == Some(row.key.as_str()));
        }
        if changed {
            self.version += 1;
        }
    }

    fn restore_calls(&mut self, row: &str, base: usize, pieces: &[LivePiece]) {
        if self.tail.choices.is_empty() {
            return;
        }
        for (at, piece) in pieces.iter().enumerate() {
            if let Some(choices) = piece.tool_id.as_ref().and_then(|id| self.tail.choices.remove(id)) {
                self.folds.put_call(row, base + at, choices);
            }
        }
    }

    /// A live reply the file now holds: the reader's folds on it move to its settled turn, before its row is built.
    pub(super) fn carry_folds(&mut self) {
        let turns = self.transcript.as_ref().map_or(&[][..], |t| &t.turns);
        // Parallel calls settle in completion order. Remove all old positions before assigning any new ones.
        let replies = self
            .tail
            .rows
            .iter()
            .filter_map(|r| match &r.kind {
                RowKind::Live(LiveRow::Reply { blocks, base, .. }) => Some((&r.id, *base, blocks)),
                _ => None,
            })
            .chain(self.tail.extends.iter().map(|e| (&e.id, e.base, &e.blocks)));
        for (row, base, pieces) in replies {
            for (at, piece) in pieces.iter().enumerate().filter(|(_, p)| p.settles_each) {
                if let Some(id) = &piece.tool_id {
                    let choices = self.folds.take_call(row, base + at);
                    if !choices.is_empty() {
                        self.tail.choices.insert(id.clone(), choices);
                    }
                }
            }
        }
        for (row, turn) in self.keys.iter().zip(turns).rev() {
            if self.tail.choices.is_empty() {
                break;
            }
            if let TurnKind::Assistant { blocks, .. } = &turn.kind {
                for (at, block) in blocks.iter().enumerate() {
                    if let Block::ToolCall { id, .. } = block
                        && let Some(choices) = self.tail.choices.remove(id)
                    {
                        self.folds.put_call(row, at, choices);
                    }
                }
            }
        }
        for (row, message) in self.tail.rows.iter().zip(&self.tail.messages) {
            if let Some(id) = message.as_deref().and_then(|m| holding(turns, m)).and_then(|at| self.keys.get(at)) {
                self.folds.rename(&row.id, id);
            }
        }
    }

    /// A reply keyed by its message until its first block settled takes its uuid's key (and its folds go with it), and
    /// one the file now holds leaves for its settled row: either way its measured height goes with it, so the rows below
    /// stay put.
    fn hand_over(&mut self, built: &[Built]) {
        for (row, message) in self.tail.rows.iter().zip(&self.tail.messages) {
            let Some(message) = message else { continue };
            if built.iter().any(|b| b.key == row.key) {
                continue;
            }
            if let Some(renamed) = built.iter().find(|b| b.message.as_deref() == Some(message.as_str())) {
                self.heights.hand_over(&row.key, &renamed.key);
                self.folds.rename(&row.id, &renamed.id);
                continue;
            }
            let turns = self.transcript.as_ref().map_or(&[][..], |t| &t.turns);
            let settled = holding(turns, message).and_then(|turn| self.rows.iter().find(|r| r.turn == turn && is_turn(r)));
            if let Some(to) = settled {
                self.heights.hand_over(&row.key, &to.key);
            }
        }
    }

    fn fresh_rev(&mut self) -> u64 {
        self.next_rev += 1;
        self.next_rev
    }
}

/// The turn holding a line of API message `message`.
fn holding(turns: &[Turn], message: &str) -> Option<usize> {
    turns.iter().position(|t| t.message_ids.iter().any(|m| m == message))
}

fn is_turn(r: &Row) -> bool {
    matches!(r.kind, RowKind::Turn(_))
}
