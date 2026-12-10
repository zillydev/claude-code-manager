//! What an open transcript gained on disk since the last look, as one `TranscriptDelta` that leaves the view equal to a
//! fresh render. Claude's tail parses only the bytes appended since (from `Session.bytes_read`, so a half-written line
//! is read once whole); Agy settles steps in place and a Codex fork's history is read from its parent, so their tails
//! re-render the session and compare turn by turn.

use std::path::PathBuf;

use ccm_domain::backend::transcript::{Block, ToolResult, TranscriptDelta, Turn, TurnKind, TurnStats};
use claude_code_manager_core::session::parse::parse_tail;
use claude_code_manager_core::session::render::{
    RenderedSession, SessionStats, TailSeam, extend_stats, render_appended, tool_result_updates,
};
use claude_code_manager_core::session::summary::Naming;
use claude_code_manager_core::store::{agy, codex};

use super::{Generating, turns};

/// The tail of one open transcript. `step` reads what changed and answers the delta for it, or `None` when nothing the
/// view shows did.
#[derive(Debug, Clone)]
pub enum Tail {
    Claude(Box<ClaudeTail>),
    Agy(RenderTail),
    Codex(RenderTail),
}

impl Tail {
    /// Reads what changed on disk since the last step; `None` when nothing the view shows did. `generating` is what an
    /// Agy tail does with the reply agy is still writing.
    pub fn step(&mut self, generating: Generating) -> Result<Option<TranscriptDelta>, String> {
        match self {
            Tail::Claude(t) => t.step(),
            Tail::Agy(t) => t.step(|path, project| agy::transcript::open_with(path, project, generating).map_err(|e| format!("{e:#}"))),
            Tail::Codex(t) => t.step(|path, project| codex::transcript::open(path, project, true).map_err(|e| format!("{e:#}"))),
        }
    }

    /// The file whose changes wake this tail: the `.jsonl`, the Agy `conversations/<id>.db` or the Codex rollout.
    pub fn path(&self) -> &std::path::Path {
        match self {
            Tail::Claude(t) => &t.path,
            Tail::Agy(t) | Tail::Codex(t) => &t.path,
        }
    }
}

/// Claude's tail: where the render stopped reading, and the state core's incremental render carries between batches.
#[derive(Debug, Clone)]
pub struct ClaudeTail {
    pub(super) path: PathBuf,
    pub(super) offset: u64,
    pub(super) naming: Naming,
    pub(super) seam: TailSeam,
    pub(super) stats: SessionStats,
    pub(super) events: usize,
    /// How many turns the view holds, and its last one, which the next batch may carry on.
    pub(super) count: usize,
    pub(super) last: Option<Turn>,
}

impl ClaudeTail {
    fn step(&mut self) -> Result<Option<TranscriptDelta>, String> {
        let read = parse_tail(&self.path, self.offset).map_err(|e| format!("{e:#}"))?;
        self.offset = read.bytes_read;
        let events = read.events;
        if events.is_empty() {
            return Ok(None);
        }
        extend_stats(&mut self.stats, &events);
        self.events += events.len();
        let before = self.naming.heading();
        self.naming.extend(&events);
        let heading = Some(self.naming.heading()).filter(|h| *h != before);

        // A slow tool's result lands in a later batch than its call: it settles the shown call, turns or not.
        let results: Vec<ToolResult> = tool_result_updates(&events).iter().map(turns::result).collect();
        if let Some(last) = &mut self.last {
            results.iter().for_each(|r| {
                last.settle(r);
            });
        }
        let rendered = render_appended(&events, &mut self.seam);
        let compact = turns::compact_summaries(&events);
        let (from, new) = self.extend(|work| {
            turns::fold_leading_results(work, &events);
            rendered.iter().for_each(|t| turns::push(work, t, &compact));
        });
        Ok(Some(TranscriptDelta {
            from,
            turns: new,
            results,
            title: heading.as_ref().map(|h| h.title.clone()),
            latest_prompt: heading.and_then(|h| h.latest_prompt),
            stats: Some(turns::stats(&self.stats, self.events)),
        }))
    }

    /// Appends through `add` behind the last shown turn, which the batch may carry on: the delta starts at that turn when
    /// it changed, after it otherwise.
    fn extend(&mut self, add: impl FnOnce(&mut Vec<Turn>)) -> (u32, Vec<Turn>) {
        let before = self.last.take();
        let mut work: Vec<Turn> = before.iter().cloned().collect();
        let base = self.count - work.len();
        add(&mut work);
        self.count = base + work.len();
        self.last = work.last().cloned();
        let skip = usize::from(before.is_some() && work.first() == before.as_ref());
        (index(base + skip), work.split_off(skip))
    }
}

/// The tail of a session rendered whole each time (Agy's, Codex's): the turns the view shows, to compare the next
/// render against.
#[derive(Debug, Clone)]
pub struct RenderTail {
    pub(super) path: PathBuf,
    pub(super) project: String,
    pub(super) shown: Vec<Turn>,
    pub(super) heading: (String, Option<String>),
    pub(super) stats: TurnStats,
}

impl RenderTail {
    fn step(
        &mut self,
        render: impl FnOnce(&std::path::Path, String) -> Result<RenderedSession, String>,
    ) -> Result<Option<TranscriptDelta>, String> {
        let next = render(&self.path, self.project.clone())?;
        let turns = turns::map_all(&next.turns, &Default::default());
        let heading = (next.title.clone(), next.latest_prompt.clone());
        let stats = turns::stats(&next.stats, next.event_count);
        let (from, results) = diff(&self.shown, &turns);
        let delta = TranscriptDelta {
            from: index(from),
            turns: turns[from..].to_vec(),
            results,
            title: (heading != self.heading).then(|| heading.0.clone()),
            latest_prompt: (heading != self.heading).then(|| heading.1.clone()).flatten(),
            stats: (stats != self.stats).then(|| stats.clone()),
        };
        self.shown = turns;
        self.heading = heading;
        self.stats = stats;
        let quiet = delta.turns.is_empty() && delta.results.is_empty() && delta.title.is_none() && delta.stats.is_none();
        Ok((!quiet).then_some(delta))
    }
}

/// Where `next` stops matching `shown`, and the results that settled on calls before that. Steps only append, so a turn
/// keeps its place and head; one whose only change is a call's result stays, and its result is reported instead.
fn diff(shown: &[Turn], next: &[Turn]) -> (usize, Vec<ToolResult>) {
    let mut results = Vec::new();
    for (i, (was, now)) in shown.iter().zip(next).enumerate() {
        if was == now {
            continue;
        }
        match settled(was, now) {
            Some(changed) => results.extend(changed),
            None => return (i, results),
        }
    }
    (shown.len().min(next.len()), results)
}

/// The results `now` adds to `was`, when nothing else about the turn changed.
fn settled(was: &Turn, now: &Turn) -> Option<Vec<ToolResult>> {
    let (TurnKind::Assistant { blocks: a, .. }, TurnKind::Assistant { blocks: b, .. }) = (&was.kind, &now.kind) else {
        return None;
    };
    let mut without = now.clone();
    let mut changed = Vec::new();
    if let TurnKind::Assistant { blocks, .. } = &mut without.kind {
        for ((old, new), slot) in a.iter().zip(b).zip(blocks.iter_mut()) {
            if let (Block::ToolCall { result: r0, .. }, Block::ToolCall { result: Some(r1), .. }) = (old, new)
                && r0.as_ref() != Some(r1)
            {
                changed.push(r1.clone());
                if let Block::ToolCall { result, .. } = slot {
                    result.clone_from(r0);
                }
            }
        }
    }
    (without == *was).then_some(changed)
}

/// A turn index on the wire; a transcript never nears four billion turns.
fn index(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(u32::MAX)
}
