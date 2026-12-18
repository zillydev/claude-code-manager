//! The live tail's rows, drawn by the builders their settled turns use, so the file taking over moves nothing: a
//! prompt in its bubble, a reply's blocks so far as a reply (its Markdown, its ∴ lines, its tool cards), a local
//! command's printed output under `⎿`, and `⎿ Stopped by you` under a reply a Stop cut. A reply continuing the file's
//! last turn draws its blocks inside that turn's row, under its one head, at the indexes the file will hold them, so
//! their folds are the settled blocks' own.

use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use rune::El;

use super::ctx::RowCtx;
use super::embed::Embed;
use super::{notes, reply, user};
use crate::state::transcript::live::{Extension, LivePiece, LiveRow, drawn};
use crate::state::transcript::{CardRef, Row, RowKind, Slot, TurnRow};
use crate::tokens::size;

#[cfg(test)]
mod tests;

pub fn row(row_: &Row, live: &LiveRow, cx: &RowCtx, embed: &dyn Embed) -> El {
    match live {
        LiveRow::Prompt { text, thumbs } => {
            let tr = TurnRow { thumbs: thumbs.iter().map(|t| (None, t.clone())).collect(), ..turn_row(Vec::new()) };
            user::prompt(row_, &tr, text, cx, embed)
        }
        LiveRow::Reply { blocks: pieces, base, open, lifted, cards, block_times } => {
            let (blocks, tr) = settled(pieces, *base, open, lifted, cards, block_times, cx);
            let model = pieces.iter().find_map(|b| b.model.as_deref());
            let effort = pieces.iter().find_map(|b| b.effort.as_deref());
            let body = reply::body(row_, &tr, &blocks, *base, cx, embed);
            reply::reply(row_, &tr, model, effort, body, cx, embed)
        }
        LiveRow::Output { text, lifted } => {
            let tr = TurnRow { lifted: lifted.clone(), ..turn_row(Vec::new()) };
            user::outcome(user::printed_under(row_, &tr, text, cx), cx)
        }
        LiveRow::Command { command, output, lifted } => {
            let tr = TurnRow { lifted: lifted.clone(), ..turn_row(Vec::new()) };
            user::command(row_, &tr, command, Some(output), cx, embed)
        }
        LiveRow::Stopped => notes::interrupted(cx),
    }
}

/// Blocks continuing settled row `row_`'s reply (`turn`), drawn under its head as the rest of its body, at the gap
/// `reply::body` leaves under its last drawn block, so the file taking them over moves nothing.
pub fn continued(row_: &Row, turn: &Turn, ext: &Extension, cx: &RowCtx, embed: &dyn Embed) -> El {
    let (blocks, tr) = settled(&ext.blocks, ext.base, &ext.open, &ext.lifted, &ext.cards, &ext.block_times, cx);
    let drawn = match (&row_.kind, &turn.kind) {
        (RowKind::Turn(settled), TurnKind::Assistant { blocks, .. }) => settled.blocks.iter().rev().find_map(|&at| blocks.get(at)),
        _ => None,
    };
    let gap = if tr.blocks.first().is_some_and(|&at| tr.block_time(at).is_some()) {
        size::ZERO
    } else {
        match drawn {
            None => size::ZERO,
            Some(Block::ToolCall { .. }) => cx.c.tool,
            Some(_) => cx.c.block,
        }
    };
    reply::body(row_, &tr, &blocks, ext.base, cx, embed).pt(gap)
}

/// The live pieces as the transcript's blocks, and the row model that draws those the mode does (indexed from `base`,
/// where the file will hold them), a tool call as its card, with `open` and `lifted` parts.
fn settled(
    pieces: &[LivePiece],
    base: usize,
    open: &[Slot],
    lifted: &[Slot],
    cards: &[(usize, CardRef)],
    block_times: &[(usize, String)],
    cx: &RowCtx,
) -> (Vec<Block>, TurnRow) {
    let (blocks, at) = drawn(cx.mode, pieces);
    let at = at.into_iter().map(|at| base + at).collect();
    let streaming = pieces.iter().enumerate().filter(|(_, p)| !p.done).map(|(n, _)| base + n).collect();
    let thumbs = pieces.iter().enumerate().flat_map(|(at, piece)| piece.thumbs.iter().map(move |t| (Some(base + at), t.clone()))).collect();
    let tr = TurnRow {
        thumbs,
        cards: cards.to_vec(),
        block_times: block_times.to_vec(),
        open: open.to_vec(),
        lifted: lifted.to_vec(),
        pending: true,
        streaming,
        ..turn_row(at)
    };
    (blocks, tr)
}

/// A row with nothing of the reader's on it yet: no time, no bookmark, no fold opened, no match.
fn turn_row(blocks: Vec<usize>) -> TurnRow {
    TurnRow {
        time: String::new(),
        bookmarked: false,
        blocks,
        block_times: Vec::new(),
        open: Vec::new(),
        lifted: Vec::new(),
        cards: Vec::new(),
        thumbs: Vec::new(),
        found: Vec::new(),
        sender: None,
        // A live reply's image files draw once the file holds its block, moments after it completes: the tail is built
        // without the window's file reads (`Reads`) to ask for them with.
        shots: Vec::new(),
        pending: false,
        streaming: Vec::new(),
        context: None,
        continued: false,
    }
}
