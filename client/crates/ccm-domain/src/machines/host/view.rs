//! The join of the live fold with the settled transcript, 1-to-1. The session file is append-only and the live fold
//! is in the file's order, so the moment the file holds any live item, it holds every item before it too: the shown
//! part of the fold is a prefix, and what draws under the transcript is the rest, in the same order. A block whose
//! message `settles_each` (Codex files each item as it finishes, so one started earlier can land later) is the
//! exception: it retires only once the file holds its own uuid.

use std::collections::{HashMap, HashSet};

use super::live::{LiveBlock, LiveOutput, LivePrompt, LiveTurn};
use crate::backend::chat::ImageAttachment;
use crate::backend::transcript::{Turn, TurnKind};

/// One item of the drawn conversation: the settled turns, then the live remainder.
#[derive(Clone, Debug, PartialEq)]
pub enum ViewItem<'a> {
    Turn(&'a Turn),
    /// Consecutive live blocks. `continues` when they extend the last settled turn's reply rather than start one.
    Reply {
        continues: bool,
        blocks: Vec<&'a LiveBlock>,
    },
    Prompt(PromptItem<'a>),
    /// A slash command's output, after the prompt that ran it.
    Output(&'a LiveOutput),
}

/// Live prompts drawn as one user turn: those the CLI took together at a turn's start are one file line (Claude's
/// `mergedSendUuids`); a prompt taken mid-turn is its own.
#[derive(Clone, Debug, PartialEq)]
pub struct PromptItem<'a> {
    pub prompts: Vec<&'a LivePrompt>,
}

impl PromptItem<'_> {
    /// The line's uuid: the last prompt's, as Claude writes a merged send.
    pub fn uuid(&self) -> Option<&str> {
        self.prompts.last().map(|p| p.prompt.0.as_str())
    }

    /// The earlier prompts merged into it.
    pub fn merged(&self) -> impl Iterator<Item = &str> {
        self.prompts.iter().take(self.prompts.len().saturating_sub(1)).map(|p| p.prompt.0.as_str())
    }

    /// The texts joined as the file line holds them.
    pub fn text(&self) -> String {
        self.prompts.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n")
    }

    /// The prompts' images, in send order.
    pub fn images(&self) -> impl Iterator<Item = &ImageAttachment> {
        self.prompts.iter().flat_map(|p| p.images.iter())
    }
}

/// What the transcript holds of the live items, for retiring them.
struct Held {
    /// The live items' uuids the turns cover: their lines, a queued prompt's sender uuid and a merged send's earlier
    /// prompts.
    shown: HashSet<String>,
    /// Lines per live API message id: a message's first n blocks are in the file.
    lines: HashMap<String, u32>,
}

impl Held {
    /// Looks up only `live`'s own uuids and message ids in `turns`, by binary search over those few: a stream's every
    /// frame scans a long session's turns rather than hashing each of their uuids into a set.
    fn of(turns: &[Turn], live: &LiveTurn) -> Held {
        let mut asked: Vec<&str> = live.blocks.iter().filter_map(|b| b.uuid.as_deref()).collect();
        for p in &live.prompts {
            asked.push(p.prompt.0.as_str());
            asked.extend(p.settled_as.as_deref());
        }
        asked.extend(live.outputs.iter().filter_map(|o| o.uuid.as_deref()));
        asked.sort_unstable();
        asked.dedup();
        let mut lines: Vec<(&str, u32)> = live.blocks.iter().map(|b| (b.message_id.as_str(), 0)).collect();
        lines.sort_unstable();
        lines.dedup();
        let mut shown = HashSet::new();
        let mut see = |u: &str| {
            if asked.binary_search(&u).is_ok() {
                shown.insert(u.to_owned());
            }
        };
        let scan = if asked.is_empty() && lines.is_empty() { &[][..] } else { turns };
        for turn in scan {
            see(&turn.uuid);
            turn.uuids.iter().chain(&turn.merged_uuids).for_each(|u| see(u));
            if let Some(u) = &turn.sent_as {
                see(u);
            }
            for id in &turn.message_ids {
                if let Ok(at) = lines.binary_search_by(|(m, _)| (*m).cmp(id.as_str())) {
                    lines[at].1 += 1;
                }
            }
        }
        Held { shown, lines: lines.into_iter().map(|(id, n)| (id.to_owned(), n)).collect() }
    }

    fn holds_block(&self, b: &LiveBlock) -> bool {
        self.holds_uuid(b) || b.index < self.lines.get(b.message_id.as_str()).copied().unwrap_or(0)
    }

    fn holds_uuid(&self, b: &LiveBlock) -> bool {
        b.uuid.as_deref().is_some_and(|u| self.shown.contains(u))
    }

    fn holds_prompt(&self, p: &LivePrompt) -> bool {
        self.shown.contains(p.prompt.0.as_str()) || p.settled_as.as_deref().is_some_and(|u| self.shown.contains(u))
    }

    fn holds_output(&self, o: &LiveOutput) -> bool {
        o.uuid.as_deref().is_some_and(|u| self.shown.contains(u))
    }
}

impl LiveTurn {
    /// The conversation to draw: `turns` (the settled transcript), then the live items it does not hold yet.
    pub fn view<'a>(&'a self, turns: &'a [Turn]) -> Vec<ViewItem<'a>> {
        let held = Held::of(turns, self);
        let cut = self.cut(&held);
        let mut rest: Vec<(u64, Live<'a>)> =
            self.blocks.iter().filter(|b| !retires(b, &held, cut)).map(|b| (b.order, Live::Block(b))).collect();
        rest.extend(self.prompts.iter().filter_map(|p| p.taken.filter(|at| *at > cut).map(|at| (at, Live::Prompt(p)))));
        rest.extend(self.outputs.iter().filter(|o| o.order > cut).map(|o| (o.order, Live::Output(o))));
        rest.sort_by_key(|(order, _)| *order);

        let mut items: Vec<ViewItem<'a>> = turns.iter().map(ViewItem::Turn).collect();
        let replies_to_last = turns.last().is_some_and(|t| matches!(t.kind, TurnKind::Assistant { .. }));
        let settled = items.len();
        for (_, live) in rest {
            match (live, items.last_mut()) {
                (Live::Block(b), Some(ViewItem::Reply { blocks, .. })) => blocks.push(b),
                (Live::Block(b), _) => {
                    let continues = items.len() == settled && replies_to_last;
                    items.push(ViewItem::Reply { continues, blocks: vec![b] });
                }
                (Live::Prompt(p), Some(ViewItem::Prompt(item))) if item.prompts.last().is_some_and(|q| merges(q, p)) => {
                    item.prompts.push(p)
                }
                (Live::Prompt(p), _) => items.push(ViewItem::Prompt(PromptItem { prompts: vec![p] })),
                (Live::Output(o), _) => items.push(ViewItem::Output(o)),
            }
        }
        items
    }

    /// Drops every live item `turns` holds, so the fold stays small; `view` is the same before and after. Returns
    /// whether anything was dropped.
    pub fn hand_over(&mut self, turns: &[Turn]) -> bool {
        let held = Held::of(turns, self);
        let cut = self.cut(&held);
        let (blocks, prompts, outputs) = (self.blocks.len(), self.prompts.len(), self.outputs.len());
        self.blocks.retain(|b| !retires(b, &held, cut));
        self.outputs.retain(|o| o.order > cut);
        // A queued prompt the file already shows was taken and written before its `Started` reached the window.
        self.prompts.retain(|p| !held.holds_prompt(p) && p.taken.is_none_or(|at| at > cut));
        blocks != self.blocks.len() || prompts != self.prompts.len() || outputs != self.outputs.len()
    }

    /// The order of the newest live item the transcript holds (0 when none): it and everything before it retire.
    /// A prompt that opens a turn is taken and `turns` do not hold it yet: their last reply is a turn's before it, which
    /// has ended. A prompt steered into a running reply leaves that reply the running turn's.
    pub fn opening_unheld(&self, turns: &[Turn]) -> bool {
        let cut = self.cut(&Held::of(turns, self));
        self.prompts.iter().any(|p| !p.mid_turn && p.taken.is_some_and(|at| at > cut))
    }

    fn cut(&self, held: &Held) -> u64 {
        let blocks = self.blocks.iter().filter(|b| held.holds_block(b)).map(|b| b.order);
        let prompts = self.prompts.iter().filter(|p| held.holds_prompt(p)).filter_map(|p| p.taken);
        let outputs = self.outputs.iter().filter(|o| held.holds_output(o)).map(|o| o.order);
        blocks.chain(prompts).chain(outputs).max().unwrap_or(0)
    }
}

/// Whether the transcript holds `b`: by its own uuid alone when its message `settles_each`, else by its place before
/// `cut`.
fn retires(b: &LiveBlock, held: &Held, cut: u64) -> bool {
    if b.settles_each { held.holds_uuid(b) } else { b.order <= cut }
}

/// Whether Claude writes `next` in the same line as `prev`: both taken at the same turn's start.
fn merges(prev: &LivePrompt, next: &LivePrompt) -> bool {
    !prev.mid_turn && !next.mid_turn && prev.turn == next.turn
}

enum Live<'a> {
    Block(&'a LiveBlock),
    Prompt(&'a LivePrompt),
    Output(&'a LiveOutput),
}
