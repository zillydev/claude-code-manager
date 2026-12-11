//! The live tail's render: turns for the lines just appended to a file a window shows, which join the turns already
//! shown as a fresh render of the whole file would draw them.

use std::collections::HashSet;

use uuid::Uuid;

use super::{
    collect_tool_results, is_message, push_turn, render_turns_with_results, starts_compaction, starts_tree, RenderedSession,
    RenderedTurn, SessionStats,
};
use crate::session::event::Event;
use crate::session::Session;

/// Where the tail stands after the turns it has sent: the user and assistant turns since the last divider (`None`
/// before any tree), whether the last one was an assistant turn, which an incoming one continues, and the API message
/// that turn ended on, whose parallel calls an incoming batch may carry on, the lines [`held`] for a line not read
/// yet, which the batch that brings it walks the path through, the drawn lines a batch may hang off, and the stats of
/// the active path drawn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TailSeam {
    pub since_compaction: Option<usize>,
    pub last_assistant: bool,
    pub last_message: Option<String>,
    pub held: HeldLines,
    pub tip: Vec<Uuid>,
    pub stats: SessionStats,
}

/// The lines a [`TailSeam`] carries, equal when their uuids are.
#[derive(Debug, Clone, Default)]
pub struct HeldLines(Vec<Event>);

impl PartialEq for HeldLines {
    fn eq(&self, other: &Self) -> bool {
        self.0.iter().map(Event::uuid).eq(other.0.iter().map(Event::uuid))
    }
}

impl Eq for HeldLines {}

/// More than the context lines an agent transcript writes ahead of its prompt; a line whose parent never lands is
/// dropped after this many.
const HELD_CAP: usize = 16;

impl HeldLines {
    /// The latest [`HELD_CAP`] of `lines`.
    fn latest(mut lines: Vec<Event>) -> Self {
        lines.drain(..lines.len().saturating_sub(HELD_CAP));
        HeldLines(lines)
    }
}

/// The context attachments of `members`, which no turn shows, written ahead of the line they hang off, and those
/// hanging off them: an agent transcript's `instructions` attachment names the `skill_listing` attachment written five
/// lines later, sometimes with more attachments chained off it before the prompt they all lead to.
fn held(members: &[Event]) -> HashSet<Uuid> {
    let here: HashSet<Uuid> = members.iter().filter_map(Event::uuid).collect();
    let mut held = HashSet::new();
    for e in members {
        let context = matches!(e, Event::Attachment(_)) && !crate::session::tree::is_queued_prompt(e);
        if let (true, Some(u), Some(parent)) = (context, e.uuid(), e.parent_uuid()) {
            if !here.contains(&parent) || held.contains(&parent) {
                held.insert(u);
            }
        }
    }
    held
}

/// Turns for lines just appended to a shown file; a null-parent line starts a tree, and a compaction's gets a divider.
/// An assistant turn first in the batch continues the shown one when `seam` says it was an assistant turn, as the
/// window's `appendTurns` merges it, so it is not counted again.
///
/// `None` when the batch's path hangs off a line before the newest turn drawn (a rewind, `--resume-session-at`, or a
/// line the view never drew): a turn already shown left the path, and only a render of the whole file draws it as it
/// now stands. `seam` is spent then.
pub fn render_appended(appended: &[Event], seam: &mut TailSeam) -> Option<Vec<RenderedTurn>> {
    let mut bounds: Vec<usize> = vec![0];
    bounds.extend((1..appended.len()).filter(|&i| starts_tree(&appended[i])));
    bounds.push(appended.len());

    let mut turns = Vec::new();
    // Held lines go on to the next piece, or batch, as context its lines may hang off; they are never its leaf.
    let mut carried = std::mem::take(&mut seam.held.0);
    let last = bounds.len() - 2;
    for (k, w) in bounds.windows(2).enumerate() {
        let own = &appended[w[0]..w[1]];
        if own.first().is_some_and(starts_compaction) {
            if let Some(n) = seam.since_compaction {
                turns.push(RenderedTurn::Compaction { messages_before: n });
            }
            *seam = TailSeam { since_compaction: Some(0), ..TailSeam::default() };
            carried.clear();
        }
        let from = carried.len();
        let piece: std::borrow::Cow<[Event]> = if from == 0 {
            own.into()
        } else {
            std::mem::take(&mut carried).into_iter().chain(own.iter().cloned()).collect::<Vec<_>>().into()
        };
        let held = held(&piece);
        carried = piece.iter().filter(|e| e.uuid().is_some_and(|u| held.contains(&u))).cloned().collect();
        let piece = &*piece;
        // A new tree is the active path's start, where a whole render's stats start.
        if own.first().is_some_and(starts_tree) {
            seam.stats = SessionStats::default();
        }
        let Some(leaf) = appended_leaf(piece, from, &held) else { continue };
        // Results come from the whole piece: a parallel call's result is a sibling off the path.
        let all: Vec<&Event> = piece.iter().collect();
        let chain = crate::session::tree::current_path(piece, leaf);
        // The first line this batch adds to the path, past the lines carried from before, and the line it hangs off.
        let first = chain.iter().find(|e| !piece[..from].iter().any(|c| c.uuid() == e.uuid()));
        let hangs_off = first.and_then(|e| e.parent_uuid());
        // A held line of this batch hangs off a line still to come, not one drawn before.
        let ahead = first.and_then(|e| e.uuid()).is_some_and(|u| held.contains(&u));
        if !ahead && hangs_off.is_some_and(|p| !seam.tip.contains(&p)) {
            return None;
        }
        let drawn = if k == 0 { seam.last_message.as_deref() } else { None };
        let path = crate::session::tree::with_parallel_calls(&all, chain, drawn);
        // A head on the message drawn last (a parallel call read in a later batch) carries that turn on.
        let head = newest_head(&path)
            .filter(|&h| !matches!(path[h], Event::Assistant(a) if a.message.id.is_some() && a.message.id.as_deref() == drawn));
        if head.is_some() || hangs_off.is_none() {
            seam.tip.clear();
        }
        seam.tip.extend(path[head.unwrap_or(0)..].iter().filter_map(|e| e.uuid()));
        with_context(&mut seam.tip, &all);
        seam.stats.fold(&path);
        let mut n = 0;
        for t in render_turns_with_results(&path, k == last, &collect_tool_results(&all)) {
            let continues = matches!(t, RenderedTurn::Assistant { .. })
                && match turns.last() {
                    Some(prev) => matches!(prev, RenderedTurn::Assistant { .. }),
                    None => seam.last_assistant,
                };
            if is_message(&t) && !continues {
                n += 1;
            }
            push_turn(&mut turns, t);
        }
        seam.since_compaction = Some(seam.since_compaction.unwrap_or(0) + n);
    }
    if let Some(t) = turns.last() {
        seam.last_assistant = matches!(t, RenderedTurn::Assistant { .. });
        seam.last_message = last_message(t);
    }
    seam.held = HeldLines::latest(carried);
    Some(turns)
}

/// The `TailSeam` that [`render_appended`] starts from once `session` has rendered as `rendered`.
pub fn tail_seam(session: &Session, rendered: &RenderedSession) -> TailSeam {
    let held = held(&session.events);
    let leaf = appended_leaf(&session.events, 0, &held);
    TailSeam {
        since_compaction: session.events.iter().any(|e| e.uuid().is_some()).then(|| {
            rendered
                .turns
                .iter()
                .rev()
                .take_while(|t| !matches!(t, RenderedTurn::Compaction { .. }))
                .filter(|t| is_message(t))
                .count()
        }),
        last_assistant: matches!(rendered.turns.last(), Some(RenderedTurn::Assistant { .. })),
        last_message: rendered.turns.last().and_then(last_message),
        held: HeldLines::latest(session.events.iter().filter(|e| e.uuid().is_some_and(|u| held.contains(&u))).cloned().collect()),
        tip: drawn_tip(&session.events, leaf),
        stats: path_stats(&session.events, leaf, rendered),
    }
}

/// The stats of the path to `leaf`, which the seam's tip carries on: the render's, unless the file's last line is a
/// context line written ahead of its parent (a `task_reminder`), whose own tree the render took them from.
fn path_stats(events: &[Event], leaf: Option<Uuid>, rendered: &RenderedSession) -> SessionStats {
    match leaf {
        Some(leaf) if Some(leaf) != crate::session::tree::resolve_leaf(events) => {
            let all: Vec<&Event> = events.iter().collect();
            super::compute_stats(&crate::session::tree::with_parallel_calls(&all, crate::session::tree::current_path(events, leaf), None))
        }
        _ => rendered.stats.clone(),
    }
}

/// The lines a render of `events` to `leaf` drew from its newest turn's [head](newest_head) on, the parallel calls'
/// lines beside them included. `leaf` is the tip a batch of the whole file would draw to, never a held line.
fn drawn_tip(events: &[Event], leaf: Option<Uuid>) -> Vec<Uuid> {
    let Some(leaf) = leaf else { return Vec::new() };
    let mut chain = crate::session::tree::current_path(events, leaf);
    let chain = chain.split_off(newest_head(&chain).unwrap_or(0));
    let Some(first) = chain.first().and_then(|e| e.uuid()) else { return Vec::new() };
    let members: Vec<&Event> = events.iter().skip_while(|e| e.uuid() != Some(first)).collect();
    let mut tip = crate::session::tree::with_parallel_calls(&members, chain, None).iter().filter_map(|e| e.uuid()).collect();
    // Context written ahead of its parent comes before the head in the file.
    with_context(&mut tip, &events.iter().collect::<Vec<_>>());
    tip
}

/// `tip` grown by the lines of `members` hanging off it through lines no turn starts at: a context line written ahead
/// of its parent joins the path once that lands, and a later batch may hang off it without cutting a drawn turn.
fn with_context(tip: &mut Vec<Uuid>, members: &[&Event]) {
    loop {
        let before = tip.len();
        for e in members.iter().filter(|e| !crate::session::tree::starts_turn(e)) {
            if let (Some(u), Some(parent)) = (e.uuid(), e.parent_uuid()) {
                if tip.contains(&parent) && !tip.contains(&u) {
                    tip.push(u);
                }
            }
        }
        if tip.len() == before {
            return;
        }
    }
}

/// Where the newest turn `path` draws begins: its last prompt or command, or the first line of its last API message.
/// A later batch may hang off any line from there on, which a whole render keeps on the path or beside it; one hanging
/// off a line before cuts a drawn turn away.
fn newest_head(path: &[&Event]) -> Option<usize> {
    let mut message = None;
    let mut head = None;
    for (i, e) in path.iter().enumerate().rev() {
        match e {
            Event::Assistant(a) => {
                let id = a.message.id.as_deref();
                if message.is_some_and(|m| m != id) {
                    break;
                }
                message = Some(id);
                head = Some(i);
            }
            _ if crate::session::tree::starts_turn(e) => return head.or(Some(i)),
            _ => {}
        }
    }
    head
}

/// The API message an assistant turn ends on.
fn last_message(t: &RenderedTurn) -> Option<String> {
    match t {
        RenderedTurn::Assistant { message_ids, .. } => message_ids.last().cloned(),
        _ => None,
    }
}

/// The tip of the path `piece` extends from among its lines after the `carried` ones: its last childless line that is
/// not a pure tool result, since parallel calls' results are siblings off the path; with only results childless, the
/// one with the longest path here. A [`held`] line is the tip only when nothing else is childless, and a line older than
/// the newest turn's first is a branch the session left, a reply still to come after a result notwithstanding.
fn appended_leaf(piece: &[Event], carried: usize, held: &HashSet<Uuid>) -> Option<uuid::Uuid> {
    let parents: std::collections::HashSet<uuid::Uuid> =
        piece.iter().filter(|e| e.uuid().is_some()).filter_map(|e| e.parent_uuid()).collect();
    let own = &piece[carried..];
    let newest = own.iter().rposition(crate::session::tree::starts_turn).unwrap_or(0);
    let (free, held): (Vec<(uuid::Uuid, &Event)>, Vec<_>) = own
        .iter()
        .enumerate()
        .filter_map(|(i, e)| e.uuid().map(|u| (i, u, e)))
        .filter(|(i, u, _)| !parents.contains(u) && (*i >= newest || held.contains(u)))
        .map(|(_, u, e)| (u, e))
        .partition(|(u, _)| !held.contains(u));
    free.iter()
        .rev()
        .find(|(_, e)| !e.is_tool_results_only())
        .map(|(u, _)| *u)
        .or_else(|| {
            // max_by_key keeps the last of equals, so a tie goes to the later result.
            free.iter().max_by_key(|(u, _)| crate::session::tree::current_path(piece, *u).len()).map(|(u, _)| *u)
        })
        .or_else(|| held.last().map(|(u, _)| *u))
        .or_else(|| crate::session::tree::resolve_leaf(own))
}
