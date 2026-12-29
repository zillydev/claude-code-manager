//! The mark lane beside a transcript: one tick per marked message (forked from, bookmarked, or where this fork began),
//! and the rows the transcript draws under those messages.

mod lane;
#[cfg(test)]
mod tests;

pub use lane::{LANE_PX, LastStep, MIN_GAP_PX, STILL_PX, StepDir, TICK_PX, merge_ticks, step_target, tick_fraction};

use std::collections::{BTreeMap, HashMap};

use crate::backend::transcript::{Block, Turn, TurnKind};
use crate::session::{LineageRefs, SessionId, SessionRow};

/// How a derived session relates to the open one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RefKind {
    Forked,
    Copied,
}

/// A session forked or copied from the open one, at `message` (a message uuid of the open session).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForkRef {
    pub session: SessionId,
    pub kind: RefKind,
    pub message: String,
}

/// Where the open session, a fork, left its parent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub parent: SessionId,
    pub parent_message: Option<String>,
}

/// One marked message of the open session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    /// Index, in the drawn list, of the message the tick is placed on.
    pub at: usize,
    /// The drawn message's `Turn::uuid`, to find it on the page.
    pub uuid: String,
    /// The `Turn::uuid` to jump to: the marked message's own, even when the mode hides it.
    pub target: String,
    /// Sessions forked here; copies get rows but never marks.
    pub forks: Vec<SessionId>,
    pub bookmarked: bool,
    pub origin: Option<Origin>,
    /// The marked message is hidden in this mode and the tick sits on the nearest earlier drawn one.
    pub hidden: bool,
}

/// What the transcript draws under one drawn message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TurnRows {
    pub refs: Vec<ForkRef>,
    pub bookmarked: bool,
    pub origin: Option<Origin>,
}

/// What `collect_marks` reads.
#[derive(Clone, Copy, Debug)]
pub struct MarkInput<'a> {
    /// Every turn of the open session, in file order.
    pub all: &'a [Turn],
    /// The indexes into `all` this mode draws, ascending (`appearance::Mode::kept`).
    pub visible: &'a [usize],
    pub derived: &'a [ForkRef],
    /// Bookmarked message uuids.
    pub bookmarks: &'a [String],
    /// The open session's own lineage, for its fork origin.
    pub lineage: Option<&'a LineageRefs>,
}

/// The lane's ticks, in transcript order, and the rows keyed by drawn index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub marks: Vec<Mark>,
    pub rows: BTreeMap<usize, TurnRows>,
}

/// The sessions forked or copied from `open`, in `rows` order; a row with no branch message has nowhere to sit.
pub fn derived_refs(rows: &[SessionRow], open: &SessionId) -> Vec<ForkRef> {
    let mut out = Vec::new();
    for row in rows {
        let l = &row.lineage;
        for (kind, from, message) in
            [(RefKind::Forked, &l.forked_from, &l.forked_from_message), (RefKind::Copied, &l.copied_from, &l.copied_from_message)]
        {
            if let (Some(from), Some(message)) = (from, message)
                && from == open
            {
                out.push(ForkRef { session: row.id.clone(), kind, message: message.clone() });
            }
        }
    }
    out
}

/// Maps forks, bookmarks and the fork origin onto turns (by any of a turn's uuids or its fork uuid), one mark per
/// message. A marked turn the mode hides attaches to the nearest earlier drawn turn, or is dropped when none is.
pub fn collect_marks(input: MarkInput<'_>) -> Marks {
    let MarkInput { all, visible, derived, bookmarks, lineage } = input;
    let mut index_of: HashMap<&str, usize> = HashMap::new();
    let own = all.iter().enumerate().flat_map(|(i, t)| std::iter::once(&t.uuid).chain(&t.uuids).map(move |id| (id, i)));
    // Fork uuids give way: a stopped OpenCode reply's is the id of the stop, the turn below it.
    let cuts = all.iter().enumerate().filter_map(|(i, t)| Some((t.fork_uuid.as_ref()?, i)));
    for (id, i) in own.chain(cuts) {
        index_of.entry(id.as_str()).or_insert(i);
    }
    let mut found: BTreeMap<usize, TurnRows> = BTreeMap::new();
    for r in derived {
        if let Some(f) = slot(&mut found, &index_of, &r.message) {
            f.refs.push(r.clone());
        }
    }
    for b in bookmarks {
        if let Some(f) = slot(&mut found, &index_of, b) {
            f.bookmarked = true;
        }
    }
    if let Some(l) = lineage
        && let (Some(parent), Some(boundary)) = (&l.forked_from, &l.fork_boundary)
        && let Some(f) = slot(&mut found, &index_of, boundary)
    {
        f.origin = Some(Origin { parent: parent.clone(), parent_message: l.forked_from_message.clone() });
    }

    let drawn_at: HashMap<usize, usize> = visible.iter().enumerate().map(|(d, &i)| (i, d)).collect();
    let drawn_by = |i: usize| (0..=i).rev().find_map(|j| drawn_at.get(&j).copied());
    // Lines with no id of their own, such as a compaction's summary, were copied with the message above them.
    let copied_to = |i: usize| (i + 1..all.len()).take_while(|&j| all[j].uuid.is_empty()).last().unwrap_or(i);
    let head = |d: usize| visible.get(d).and_then(|&i| all.get(i)).map_or_else(String::new, |t| t.uuid.clone());
    let mut out = Marks::default();
    for (i, f) in found {
        let forks: Vec<SessionId> = f.refs.iter().filter(|r| r.kind == RefKind::Forked).map(|r| r.session.clone()).collect();
        let target = all[i].uuid.clone();
        let marked = !forks.is_empty() || f.bookmarked || f.origin.is_some();
        if let (Some(_), Some(host)) = (&f.origin, drawn_by(copied_to(i))) {
            out.rows.entry(host).or_default().origin.clone_from(&f.origin);
        }
        if let Some(&d) = drawn_at.get(&i) {
            let row = out.rows.entry(d).or_default();
            row.refs.extend(f.refs.iter().cloned());
            row.bookmarked |= f.bookmarked;
            if marked {
                out.marks.push(Mark { at: d, uuid: head(d), target, forks, bookmarked: f.bookmarked, origin: f.origin, hidden: false });
            }
            continue;
        }
        let Some(host) = drawn_by(i).filter(|_| marked) else { continue };
        out.marks.push(Mark { at: host, uuid: head(host), target, forks, bookmarked: f.bookmarked, origin: f.origin, hidden: true });
    }
    out
}

fn slot<'m>(found: &'m mut BTreeMap<usize, TurnRows>, index_of: &HashMap<&str, usize>, id: &str) -> Option<&'m mut TurnRows> {
    index_of.get(id).map(|&i| found.entry(i).or_default())
}

/// The bookmarks one toggle on a turn flips: every one its lines hold (head `uuid` and the `uuids` it covers), so a
/// merged reply bookmarked at any line clears in one go, else its head alone.
pub fn bookmark_toggles(uuid: &str, uuids: &[String], bookmarks: &[String]) -> Vec<String> {
    let mut held: Vec<String> = Vec::new();
    for id in std::iter::once(uuid).chain(uuids.iter().map(String::as_str)) {
        if bookmarks.iter().any(|b| b == id) && !held.iter().any(|h| h == id) {
            held.push(id.to_owned());
        }
    }
    if held.is_empty() { vec![uuid.to_owned()] } else { held }
}

/// A tick's tooltip and accessible label; `mode_name` names the mode that hides a hidden mark's message.
pub fn mark_title(mark: &Mark, snippet: &str, mode_name: &str) -> String {
    let mut kinds = Vec::new();
    if !mark.forks.is_empty() {
        kinds.push("Forked from");
    }
    if mark.bookmarked {
        kinds.push("Bookmark");
    }
    if mark.origin.is_some() {
        kinds.push("This session was forked from its parent here");
    }
    let n = mark.forks.len();
    let count = match n {
        0 => String::new(),
        1 => " · 1 fork".to_owned(),
        n => format!(" · {n} forks"),
    };
    let hidden = if mark.hidden { format!("Hidden in {mode_name} mode: ") } else { String::new() };
    format!("{hidden}{}: {snippet}{count}", kinds.join(" · "))
}

/// A short line of what a message says, for a tick's label: a prompt's text, a reply's text or first tool's name, a
/// command, on one line and cut like a title.
pub fn turn_snippet(turn: &Turn) -> String {
    let s = match &turn.kind {
        TurnKind::User { text, .. } => text.clone(),
        TurnKind::Assistant { blocks, .. } => {
            let text = blocks.iter().find_map(|b| if let Block::Text { text } = b { Some(text.clone()) } else { None });
            let call = || blocks.iter().find_map(|b| if let Block::ToolCall { name, .. } = b { Some(name.clone()) } else { None });
            text.or_else(call).unwrap_or_default()
        }
        TurnKind::Command { command, .. } => command.clone(),
        TurnKind::Bash { command, .. } if !command.is_empty() => format!("! {command}"),
        _ => String::new(),
    };
    crate::naming::truncate_title(&s)
}
