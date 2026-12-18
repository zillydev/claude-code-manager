//! The transcript's rows, a pure function of the turns, the appearance mode, the reader's folds and find's reveal, and
//! the marks: one row per turn the mode keeps and draws, each followed by its fork marker and fork origin rows. Each
//! row carries what its builder needs and nothing it must look up: its time as drawn, whether it is bookmarked, which
//! blocks draw, which parts are open or lifted, and the gap above it (Rune collapses no margins, so a
//! row takes the collapsed gap as padding).

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};

use ccm_domain::SessionId;
use ccm_domain::appearance::{Fold, Mode, SummaryFold, TaskFold, Visibility};
use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use ccm_domain::details::turn_context;
use ccm_domain::marks::{Marks, RefKind, TurnRows};

use super::folds::{FoldKey, Folds, Part};
use super::found::Found;
use super::images::{Images, Thumb};
use super::parts::{CardRef, Parts, TurnParts};
use super::shots::Shots;
use crate::transcript::find::SegId;

/// The space above a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Gap {
    /// The first row: the scroller's own padding is above it.
    None,
    Row,
    /// Round a compaction divider.
    Divider,
    /// A peer message under a reply or another peer message.
    Stacked,
    /// `Stopped by you` under the reply it stopped.
    Tucked,
}

/// A foldable part of a turn: its block (`None` for the turn's own body) and which part.
pub type Slot = (Option<usize>, Part);

/// A turn as its row draws it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TurnRow {
    /// The time over the turn, as the reader's clock reads it (`--:--` when the file has none).
    pub time: String,
    pub bookmarked: bool,
    /// A reply's blocks the mode draws, in order.
    pub blocks: Vec<usize>,
    /// In-turn timestamps drawn above specific blocks (`(block_idx, clock)`), by Rule 1.
    pub block_times: Vec<(usize, String)>,
    pub open: Vec<Slot>,
    pub lifted: Vec<Slot>,
    /// Each drawn tool call's card, by block.
    pub cards: Vec<(usize, CardRef)>,
    /// The turn's images: the prompt's under `None`, a tool result's under its block.
    pub thumbs: Vec<(Option<usize>, Thumb)>,
    /// Find's matches in what the turn draws, by the piece that draws them.
    pub found: Vec<Found>,
    /// A peer message's sender when the session names it otherwise than its id (a subagent by its Agent call).
    pub sender: Option<String>,
    /// The image files each text block names, as its document draws them.
    pub shots: Vec<(usize, Shots)>,
    /// Its calls may still run (live blocks, or the running turn's last reply): one with no result draws none yet.
    pub pending: bool,
    /// The live text blocks still arriving: their Markdown streams (still), holding an open diagram fence back.
    pub streaming: Vec<usize>,
    /// A settled reply's footer: its context window and the move since the reply drawn before it.
    pub context: Option<String>,
    /// Live blocks continue the reply below it: its footer waits to draw once below the whole reply.
    pub continued: bool,
}

impl TurnRow {
    pub fn card(&self, block: usize) -> Option<&CardRef> {
        self.cards.iter().find(|(b, _)| *b == block).map(|(_, c)| c)
    }

    pub fn block_time(&self, block: usize) -> Option<&str> {
        self.block_times.iter().find(|(b, _)| *b == block).map(|(_, t)| t.as_str())
    }

    /// The images under `block` (`None`: the prompt's).
    pub fn thumbs(&self, block: Option<usize>) -> impl Iterator<Item = Thumb> + '_ {
        self.thumbs.iter().filter(move |(b, _)| *b == block).map(|(_, t)| t.clone())
    }

    pub fn is_open(&self, block: Option<usize>, part: Part) -> bool {
        self.open.contains(&(block, part))
    }

    pub fn is_lifted(&self, block: Option<usize>, part: Part) -> bool {
        self.lifted.contains(&(block, part))
    }

    pub fn streams(&self, block: usize) -> bool {
        self.streaming.contains(&block)
    }

    pub fn shots(&self, block: usize) -> Option<&Shots> {
        self.shots.iter().find(|(b, _)| *b == block).map(|(_, s)| s)
    }

    /// Find's matches in the piece `seg` draws.
    pub fn found(&self, seg: SegId) -> Option<&Found> {
        self.found.iter().find(|f| f.seg == seg)
    }

    /// The footer it draws now.
    pub fn footer(&self) -> Option<&str> {
        self.context.as_deref().filter(|_| !self.continued)
    }
}

/// A session forked or copied at a turn, as its marker's chip names it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ForkChip {
    pub session: SessionId,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowKind {
    Turn(TurnRow),
    /// `⑂ N forked from here` and a chip per fork or copy.
    Forks(Vec<ForkChip>),
    /// `⮌ forked from here · above is copied from` and the parent: a chip naming it when it is listed, else its id's
    /// start as plain text. `says` words it.
    Origin {
        parent: SessionId,
        label: String,
        listed: bool,
        message: Option<String>,
        says: OriginSays,
    },
    /// What the host streams or was sent and the file does not hold yet (`live::LiveRow`).
    Live(super::live::LiveRow),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The row's element key: `turn:`, `forks:` or `origin:` and the turn's key, stable across deltas and modes.
    pub key: String,
    /// The turn's own key (`rows::row_keys`), which folds and the jump name it by.
    pub id: String,
    /// Index into the transcript's turns.
    pub turn: usize,
    pub kind: RowKind,
    pub gap: Gap,
    /// Changes whenever what the row draws does: the memo version its builder runs under.
    pub rev: u64,
    /// Its turn's text may hold a table, which lays out to the reading column's width: the one row a width change
    /// rebuilds.
    pub tables: bool,
}

/// A turn's content revision, and whether its text may hold a table (`transcript::tables::in_turn`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TurnRev {
    pub n: u64,
    pub tables: bool,
}

impl TurnRev {
    /// A fresh revision (`next` on) for `turn`'s content.
    pub fn next(next: &mut u64, turn: &Turn) -> TurnRev {
        *next += 1;
        TurnRev { n: *next, tables: crate::transcript::tables::in_turn(turn) }
    }
}

/// How a fork's origin marker reads: the parent's turns above it copied into this file (Claude, Agy), read from the
/// parent's (Codex), or, at the top, not on disk at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OriginSays {
    Copied,
    FromParent,
    NotOnDisk,
}

/// What the rows read besides the turns and folds.
pub struct RowInput<'a> {
    pub mode: &'static Mode,
    /// The marks over the drawn turns, and the indexes the mode keeps (`Mode::kept`) they are counted against.
    pub marks: &'a Marks,
    pub kept: &'a [usize],
    /// A derived or parent session's chip label, `None` when the list does not hold it.
    pub chip: &'a dyn Fn(&SessionId, RefKind) -> Option<String>,
    /// A turn's time as drawn.
    pub clock: &'a dyn Fn(Option<i64>) -> String,
    /// Each turn's cards and images, and the images' decoded sizes.
    pub parts: &'a Parts,
    pub images: &'a Images,
    /// Find's matches by turn.
    pub found: &'a dyn Fn(usize) -> Vec<Found>,
    /// The image files each turn's text blocks name, as drawn now.
    pub shots: &'a HashMap<usize, Vec<(usize, Shots)>>,
    /// The turn whose calls may still run: the file's last turn, while a turn runs and that turn is a reply.
    pub pending: Option<usize>,
    /// The parent's turns above a fork are read from the parent's file (`Provider::forks_read_parent`).
    pub from_parent: bool,
    /// A fork whose parent's file is gone: its marker heads the transcript, with no turns above it.
    pub orphan_of: Option<&'a SessionId>,
    /// The row live blocks continue (`live::Extension`).
    pub continued: Option<&'a str>,
}

/// The kind of row above, for the next row's gap.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Above {
    Nothing,
    Reply,
    Peer,
    /// A compaction divider; with its summary drawn under it, the next row sits a row gap away.
    Divider {
        summary: bool,
    },
    Other,
}

/// The rows for `turns` (`keys` from `rows::row_keys`, `revs` each turn's content revision).
pub fn build(turns: &[Turn], keys: &[String], revs: &[TurnRev], folds: &Folds, input: &RowInput<'_>) -> Vec<Row> {
    let mut out = Vec::with_capacity(input.kept.len() + 1);
    let mut above = Above::Nothing;
    // The last drawn reply's context window, which the next one's footer counts its move from.
    let mut context = None;
    let empty = TurnRows::default();
    // Headed by the first drawn turn, which it sits above.
    if let (Some(parent), Some(&at)) = (input.orphan_of, input.kept.first()) {
        let id = keys.get(at).map_or("", String::as_str);
        let kind = origin(input, parent, None, OriginSays::NotOnDisk);
        out.push(row("origin:head".to_owned(), id, at, kind, next_gap(&mut above), 0));
    }
    for (drawn, &at) in input.kept.iter().enumerate() {
        let (Some(turn), Some(id)) = (turns.get(at), keys.get(at)) else { continue };
        let rev = revs.get(at).copied().unwrap_or_default();
        let marked = input.marks.rows.get(&drawn).unwrap_or(&empty);
        if input.mode.turn_draws(turn, |_| false) {
            let mut tr = turn_row(at, turn, id, marked.bookmarked, folds, input);
            tr.continued = input.continued.and_then(|k| k.strip_prefix("turn:")) == Some(id.as_str());
            if let TurnKind::Assistant { context_tokens: Some(n @ 1..), .. } = turn.kind {
                tr.context = (!tr.pending).then(|| turn_context(n, context));
                context = Some(n);
            }
            let kind = RowKind::Turn(tr);
            let gap = gap(&mut above, shape(turn, input.mode));
            out.push(Row { tables: rev.tables, ..row(format!("turn:{id}"), id, at, kind, gap, rev.n) });
        }
        let chips: Vec<ForkChip> = marked
            .refs
            .iter()
            .map(|r| ForkChip { session: r.session.clone(), label: chip_label(r.kind, (input.chip)(&r.session, r.kind), &r.session) })
            .collect();
        if !chips.is_empty() {
            out.push(row(format!("forks:{id}"), id, at, RowKind::Forks(chips), next_gap(&mut above), rev.n));
        }
        if let Some(o) = &marked.origin {
            let says = if input.from_parent { OriginSays::FromParent } else { OriginSays::Copied };
            let kind = origin(input, &o.parent, o.parent_message.clone(), says);
            out.push(row(format!("origin:{id}"), id, at, kind, next_gap(&mut above), rev.n));
        }
    }
    out
}

fn origin(input: &RowInput<'_>, parent: &SessionId, message: Option<String>, says: OriginSays) -> RowKind {
    let label = (input.chip)(parent, RefKind::Forked);
    RowKind::Origin { parent: parent.clone(), listed: label.is_some(), label: label.unwrap_or_else(|| short_id(parent)), message, says }
}

fn row(key: String, id: &str, turn: usize, kind: RowKind, gap: Gap, rev: u64) -> Row {
    let rev = memo(rev, gap, &kind);
    Row { key, id: id.to_owned(), turn, kind, gap, rev, tables: false }
}

/// A row's memo version: its turn's content revision and everything it draws.
fn memo(rev: u64, gap: Gap, kind: &RowKind) -> u64 {
    let mut h = DefaultHasher::new();
    (rev, gap, kind).hash(&mut h);
    h.finish()
}

/// Turn row `row` (of `turn` at content revision `rev`) again after find's active match moved onto or off it: only its
/// matches and the parts find holds open change. True when what it draws did.
pub fn refind(row: &mut Row, turn: &Turn, rev: u64, found: Vec<Found>, folds: &Folds, mode: &Mode, parts: Option<&TurnParts>) -> bool {
    let RowKind::Turn(tr) = &mut row.kind else { return false };
    let (open, lifted) = chosen(&row.id, &turn_slots(mode, turn, parts, &tr.blocks), folds);
    if (&tr.found, &tr.open, &tr.lifted) == (&found, &open, &lifted) {
        return false;
    }
    (tr.found, tr.open, tr.lifted) = (found, open, lifted);
    row.rev = memo(rev, row.gap, &row.kind);
    true
}

/// Turn row `row` (of a turn at content revision `rev`) with live blocks continuing it or not; true when that changed it.
pub fn continue_row(row: &mut Row, rev: u64, continued: bool) -> bool {
    let RowKind::Turn(tr) = &mut row.kind else { return false };
    if tr.continued == continued {
        return false;
    }
    tr.continued = continued;
    row.rev = memo(rev, row.gap, &row.kind);
    true
}

/// A fork's chip says its label; a copy's says `<title> (copy)`; one the list lacks says its id's start.
fn chip_label(kind: RefKind, label: Option<String>, session: &SessionId) -> String {
    match (kind, label) {
        (RefKind::Forked, Some(l)) => l,
        (RefKind::Copied, Some(l)) => format!("{l} (copy)"),
        (_, None) => short_id(session),
    }
}

/// How much of a session id names it where its title is unknown.
const SHORT_ID: usize = 8;

fn short_id(session: &SessionId) -> String {
    session.as_str().chars().take(SHORT_ID).collect()
}

fn next_gap(above: &mut Above) -> Gap {
    let gap = if *above == Above::Nothing { Gap::None } else { Gap::Row };
    *above = Above::Other;
    gap
}

/// What the gap rule tells apart in a row, settled or live: a live row reads as the turn it settles as.
#[derive(Clone, Copy)]
pub(super) enum Shape {
    Reply,
    Peer,
    /// A compaction divider, and whether its summary draws under it.
    Compaction {
        summary: bool,
    },
    Interrupted,
    Other,
}

fn shape(turn: &Turn, mode: &Mode) -> Shape {
    match &turn.kind {
        TurnKind::Assistant { .. } => Shape::Reply,
        TurnKind::PeerMessage { .. } => Shape::Peer,
        TurnKind::Interrupted => Shape::Interrupted,
        TurnKind::Compaction { summary, .. } => {
            Shape::Compaction { summary: summary.as_deref().is_some_and(|s| !s.trim().is_empty()) && summary_shown(mode) }
        }
        _ => Shape::Other,
    }
}

/// The gap above a row shaped `shape` under `above`, moving `above` past it.
pub(super) fn gap(above: &mut Above, shape: Shape) -> Gap {
    let gap = match (*above, shape) {
        (Above::Nothing, Shape::Compaction { .. }) => Gap::Divider,
        (Above::Nothing, _) => Gap::None,
        (_, Shape::Compaction { .. }) | (Above::Divider { summary: false }, _) => Gap::Divider,
        (Above::Reply | Above::Peer, Shape::Peer) => Gap::Stacked,
        (Above::Reply, Shape::Interrupted) => Gap::Tucked,
        _ => Gap::Row,
    };
    *above = above_of(shape);
    gap
}

fn above_of(shape: Shape) -> Above {
    match shape {
        Shape::Reply => Above::Reply,
        Shape::Peer => Above::Peer,
        Shape::Compaction { summary } => Above::Divider { summary },
        Shape::Interrupted | Shape::Other => Above::Other,
    }
}

/// What a row after settled rows `rows` (of `turns`, as `mode` draws them) sits under: the live tail's first row.
pub(super) fn above_last(rows: &[Row], turns: &[Turn], mode: &Mode) -> Above {
    match rows.last() {
        None => Above::Nothing,
        Some(r @ Row { kind: RowKind::Turn(_), .. }) => turns.get(r.turn).map_or(Above::Other, |t| above_of(shape(t, mode))),
        Some(_) => Above::Other,
    }
}

fn summary_shown(mode: &Mode) -> bool {
    mode.compaction_summary.show == SummaryFold::Open
}

/// The blocks of reply `blocks` the mode draws, in order (`parts` its cards).
pub fn drawn_blocks(mode: &Mode, parts: Option<&TurnParts>, blocks: &[Block]) -> Vec<usize> {
    blocks.iter().enumerate().filter(|(b, block)| drawn(mode, parts, *b, block)).map(|(b, _)| b).collect()
}

/// Whether a reply's block draws. With tool calls hidden, a question stays only as the answer its card reads from it:
/// the domain's `is_answered_ask` keeps any result in the answer format, and the bubble needs one of its questions.
fn drawn(mode: &Mode, parts: Option<&TurnParts>, b: usize, block: &Block) -> bool {
    let card_hidden = || {
        let answered = parts.and_then(|p| p.card(b)).map(|c| c.answer.is_some());
        mode.tool_calls == Visibility::Hidden && answered == Some(false)
    };
    mode.block_shown(block) == Some(true) && !(matches!(block, Block::ToolCall { .. }) && card_hidden())
}

fn turn_row(at: usize, turn: &Turn, id: &str, bookmarked: bool, folds: &Folds, input: &RowInput<'_>) -> TurnRow {
    let mode = input.mode;
    let parts = input.parts.get(at);
    let blocks = match &turn.kind {
        TurnKind::Assistant { blocks: all, .. } => drawn_blocks(mode, parts, all),
        _ => Vec::new(),
    };
    let cards = blocks.iter().filter_map(|&b| Some((b, parts?.card(b)?.clone()))).collect();
    let (open, lifted) = chosen(id, &turn_slots(mode, turn, parts, &blocks), folds);
    let thumbs = parts.map(|p| p.images.iter().map(|(b, id)| (*b, input.images.thumb(*id))).collect()).unwrap_or_default();
    let (time, found, sender) = ((input.clock)(turn.at_ms), (input.found)(at), parts.and_then(|p| p.sender.clone()));
    let block_times = match &turn.kind {
        TurnKind::Assistant { blocks: all, block_times: raw, .. } => in_turn_times(&time, all, raw, &blocks, input.clock),
        _ => Vec::new(),
    };
    let shots = input.shots.get(&at).cloned().unwrap_or_default();
    TurnRow {
        time,
        bookmarked,
        blocks,
        block_times,
        open,
        lifted,
        cards,
        thumbs,
        found,
        sender,
        shots,
        pending: input.pending == Some(at),
        streaming: Vec::new(),
        context: None,
        continued: false,
    }
}

/// `turn`'s foldable parts and whether the mode opens each (`blocks` the reply's drawn blocks, `parts` its cards).
fn turn_slots(mode: &Mode, turn: &Turn, parts: Option<&TurnParts>, blocks: &[usize]) -> BTreeMap<Slot, bool> {
    let mut slots = BTreeMap::new();
    match &turn.kind {
        TurnKind::Assistant { blocks: all, .. } => {
            for (b, block) in blocks.iter().filter_map(|&b| Some((b, all.get(b)?))) {
                block_slots(mode, b, block, parts.and_then(|p| p.card(b)), &mut slots);
            }
        }
        TurnKind::TaskNotification { .. } => {
            slots.insert((None, Part::Body), mode.task_notifications.show == TaskFold::Open);
        }
        TurnKind::PeerMessage { .. } => {
            slots.insert((None, Part::Body), false);
        }
        TurnKind::Compaction { .. } => {
            slots.insert((None, Part::Body), summary_shown(mode));
        }
        TurnKind::Bash { .. } | TurnKind::Command { .. } => {
            slots.insert((None, Part::Body), true);
        }
        TurnKind::User { .. } | TurnKind::System { .. } | TurnKind::ApiError { .. } | TurnKind::Interrupted => {}
    }
    slots
}

/// Block `b`'s foldable parts and whether the mode opens each (`card` its card, when read).
pub(super) fn block_slots(mode: &Mode, b: usize, block: &Block, card: Option<&CardRef>, slots: &mut BTreeMap<Slot, bool>) {
    match block {
        Block::Thinking { .. } => {
            slots.insert((Some(b), Part::Thinking), mode.thinking == Fold::Open);
        }
        Block::ToolCall { name, result, .. } => {
            // The diffs knob opens an input that draws as a diff, as the card decides it.
            let input_part = match card {
                Some(c) if c.is_diff() => mode.diffs,
                Some(_) => mode.tool_input,
                None => mode.input_part(name),
            };
            slots.insert((Some(b), Part::Input), input_part.show == Fold::Open);
            slots.insert((Some(b), Part::Output), mode.tool_output.show == Fold::Open);
            if result.as_ref().is_some_and(|r| r.file_changes.is_some()) {
                slots.insert((Some(b), Part::Changes), mode.diffs.show == Fold::Open);
            }
        }
        Block::Text { .. } | Block::Narration { .. } => {}
    }
}

/// The slots of turn `id` that draw open (the reader's choice over the mode's default) and those lifted.
pub(super) fn chosen(id: &str, slots: &BTreeMap<Slot, bool>, folds: &Folds) -> (Vec<Slot>, Vec<Slot>) {
    let key = |(block, part): Slot| FoldKey::new(id, block, part);
    let open = slots.iter().filter(|(slot, default)| folds.is_open(&key(**slot), **default)).map(|(slot, _)| *slot).collect();
    let lifted = slots.keys().filter(|slot| folds.is_lifted(&key(**slot))).copied().collect();
    (open, lifted)
}

/// Rule 1 in-turn timestamps: the first drawn block uses the turn header; every subsequent assistant `Text`
/// block starting a new step (after any tool call or prior text) and any subsequent non-text step whose
/// formatted minute differs from the last shown timestamp receives its own timestamp.
pub(super) fn in_turn_times(
    turn_time: &str,
    all: &[Block],
    raw_times: &[Option<i64>],
    drawn: &[usize],
    clock: &dyn Fn(Option<i64>) -> String,
) -> Vec<(usize, String)> {
    in_turn_times_from(
        (!turn_time.is_empty() && turn_time != "--:--").then(|| turn_time.to_owned()),
        true,
        None,
        all,
        raw_times,
        drawn,
        0,
        clock,
    )
}

/// Continues Rule 1 into live blocks starting at `base` after a settled reply (`settled_row`, `settled_blocks`).
pub(super) fn continuation_times(
    settled_row: &TurnRow,
    settled_blocks: &[Block],
    live_blocks: &[Block],
    live_times: &[Option<i64>],
    live_drawn: &[usize],
    base: usize,
    clock: &dyn Fn(Option<i64>) -> String,
) -> Vec<(usize, String)> {
    let last_shown = settled_row
        .block_times
        .last()
        .map(|(_, t)| t.clone())
        .or_else(|| (!settled_row.time.is_empty() && settled_row.time != "--:--").then(|| settled_row.time.clone()));
    let prev_idx = settled_row.blocks.last().copied();
    let step_stamped = match prev_idx {
        None => true,
        Some(prev) => !settled_blocks[prev..].iter().any(|b| matches!(b, Block::ToolCall { .. })),
    };
    let prev_is_text = prev_idx.and_then(|p| settled_blocks.get(p)).is_some_and(|b| matches!(b, Block::Text { .. }));
    let mut combined: Vec<Block> = Vec::with_capacity(live_blocks.len() + 1);
    let mut raw: Vec<Option<i64>> = Vec::with_capacity(live_times.len() + 1);
    let mut drawn_shifted: Vec<usize> = Vec::with_capacity(live_drawn.len());
    let (prev_sentinel, offset) = if prev_idx.is_some() {
        // Carry one sentinel block representing whether the settled reply ended on text or a tool step.
        combined.push(if !step_stamped {
            Block::ToolCall {
                id: String::new(),
                name: String::new(),
                input_json: String::new(),
                summary: String::new(),
                result: None,
                context_tokens: None,
            }
        } else if prev_is_text {
            Block::Text { text: String::new() }
        } else {
            Block::Thinking { text: String::new(), summarized: true }
        });
        raw.push(None);
        (Some(0), 1)
    } else {
        (None, 0)
    };
    combined.extend_from_slice(live_blocks);
    raw.extend_from_slice(live_times);
    drawn_shifted.extend(live_drawn.iter().map(|&i| i + offset));
    in_turn_times_from(last_shown, step_stamped, prev_sentinel, &combined, &raw, &drawn_shifted, base, clock)
        .into_iter()
        .map(|(i, t)| (i - offset, t))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn in_turn_times_from(
    mut last_shown: Option<String>,
    mut step_stamped: bool,
    mut prev_idx: Option<usize>,
    all: &[Block],
    raw_times: &[Option<i64>],
    drawn: &[usize],
    base: usize,
    clock: &dyn Fn(Option<i64>) -> String,
) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for &at in drawn {
        let Some(block) = all.get(at) else { continue };
        if let Some(prev) = prev_idx {
            let saw_tool = all[prev..at].iter().any(|b| matches!(b, Block::ToolCall { .. }));
            let prev_is_text = matches!(all.get(prev), Some(Block::Text { .. }));
            let cur_is_text = matches!(block, Block::Text { .. });
            if saw_tool || (prev_is_text && cur_is_text) {
                step_stamped = false;
            }
            if let Some(ms) = raw_times.get(at).copied().flatten() {
                let formatted = clock(Some(ms));
                let minute_changed = last_shown.as_deref() != Some(formatted.as_str());
                if (cur_is_text && !step_stamped) || minute_changed {
                    out.push((base + at, formatted.clone()));
                    last_shown = Some(formatted);
                    step_stamped = true;
                }
            }
        }
        prev_idx = Some(at);
    }
    out
}
