//! The live tail's render: turns for the lines just appended to a file a window shows, which join the turns already
//! shown as a fresh render of the whole file would draw them.

use std::collections::HashSet;

use uuid::Uuid;

use super::{
    collect_tool_results, is_message, push_turn, render_turns_with_results, starts_compaction, starts_tree, RenderedSession,
    RenderedTurn,
};
use crate::session::event::Event;
use crate::session::Session;

/// Where the tail stands after the turns it has sent: the user and assistant turns since the last divider (`None`
/// before any tree), whether the last one was an assistant turn, which an incoming one continues, and the API message
/// that turn ended on, whose parallel calls an incoming batch may carry on, and the lines [`held`] for a line not read
/// yet, which the batch that brings it walks the path through.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TailSeam {
    pub since_compaction: Option<usize>,
    pub last_assistant: bool,
    pub last_message: Option<String>,
    pub held: HeldLines,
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
        let context = matches!(e, Event::Attachment(a) if a.attachment.get("type").and_then(|t| t.as_str()) != Some("queued_command"));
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
pub fn render_appended(appended: &[Event], seam: &mut TailSeam) -> Vec<RenderedTurn> {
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
        let Some(leaf) = appended_leaf(piece, from, &held) else { continue };
        // Results come from the whole piece: a parallel call's result is a sibling off the path.
        let all: Vec<&Event> = piece.iter().collect();
        let drawn = if k == 0 { seam.last_message.as_deref() } else { None };
        let path = crate::session::tree::with_parallel_calls(&all, crate::session::tree::current_path(piece, leaf), drawn);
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
    turns
}

/// The `TailSeam` that [`render_appended`] starts from once `session` has rendered as `rendered`.
pub fn tail_seam(session: &Session, rendered: &RenderedSession) -> TailSeam {
    let held = held(&session.events);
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
    }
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
/// one with the longest path here. A [`held`] line is the tip only when nothing else is childless.
fn appended_leaf(piece: &[Event], carried: usize, held: &HashSet<Uuid>) -> Option<uuid::Uuid> {
    let parents: std::collections::HashSet<uuid::Uuid> =
        piece.iter().filter(|e| e.uuid().is_some()).filter_map(|e| e.parent_uuid()).collect();
    let (free, held): (Vec<(uuid::Uuid, &Event)>, Vec<_>) = piece[carried..]
        .iter()
        .filter_map(|e| e.uuid().map(|u| (u, e)))
        .filter(|(u, _)| !parents.contains(u))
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
        .or_else(|| crate::session::tree::resolve_leaf(&piece[carried..]))
}
