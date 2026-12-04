//! The live tail's rows, drawn by the builders their settled turns use, so the file taking over moves nothing: a
//! prompt in its bubble, a reply's blocks so far as a reply (its Markdown, its ∴ lines, its tool cards), a local
//! command's printed output under `⎿`, and `⎿ Stopped by you` under a reply a Stop cut. A reply continuing the file's
//! last turn draws its blocks inside that turn's row, under its one head.

use std::sync::Arc;

use ccm_core::store::tool_summary;
use ccm_domain::backend::chat::BlockKind;
use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use rune::El;

use super::ctx::RowCtx;
use super::embed::Embed;
use super::{notes, reply, user};
use crate::state::transcript::live::{LivePiece, LiveRow};
use crate::state::transcript::{CardRef, Row, RowKind, TurnRow};
use crate::tokens::size;
use crate::transcript::cards::{Names, card};

pub fn row(row_: &Row, live: &LiveRow, cx: &RowCtx, embed: &dyn Embed) -> El {
    match live {
        LiveRow::Prompt { text } => user::prompt(row_, &turn_row(Vec::new()), text, cx, embed),
        LiveRow::Reply { blocks: pieces } => {
            let (blocks, tr) = settled(pieces);
            let model = pieces.iter().find_map(|b| b.model.clone());
            reply::reply(row_, &tr, model.as_deref(), None, &blocks, cx, embed)
        }
        LiveRow::Output { text } => user::outcome(user::printed(text, cx), cx),
        LiveRow::Command { command, output } => user::command(row_, &turn_row(Vec::new()), command, Some(output), cx),
        LiveRow::Stopped => notes::interrupted(cx),
    }
}

/// Blocks continuing settled row `row_`'s reply (`turn`), drawn under its head as the rest of its body, at the gap
/// `reply::body` leaves under its last drawn block, so the file taking them over moves nothing; their folds are their
/// own (`live:` and the row's id), never the settled blocks'.
pub fn continued(row_: &Row, turn: &Turn, pieces: &[LivePiece], cx: &RowCtx, embed: &dyn Embed) -> El {
    let (blocks, tr) = settled(pieces);
    let own = Row { id: format!("live:{}", row_.id), ..row_.clone() };
    let drawn = match (&row_.kind, &turn.kind) {
        (RowKind::Turn(settled), TurnKind::Assistant { blocks, .. }) => settled.blocks.iter().rev().find_map(|&at| blocks.get(at)),
        _ => None,
    };
    let gap = match drawn {
        None => size::ZERO,
        Some(Block::ToolCall { .. }) => cx.c.tool,
        Some(_) => cx.c.block,
    };
    reply::body(&own, &tr, &blocks, cx, embed).pt(gap)
}

/// The live pieces as the transcript's blocks, and the row model that draws every one of them, a tool call as its card.
fn settled(pieces: &[LivePiece]) -> (Vec<Block>, TurnRow) {
    let blocks: Vec<Block> = pieces.iter().map(block).collect();
    let cards = blocks.iter().enumerate().filter_map(|(at, b)| match b {
        Block::ToolCall { name, input_json, summary, .. } => {
            Some((at, CardRef(Arc::new(card(name, input_json, summary, None, &Names::default())))))
        }
        _ => None,
    });
    let mut tr = turn_row((0..blocks.len()).collect());
    tr.cards = cards.collect();
    (blocks, tr)
}

fn block(p: &LivePiece) -> Block {
    match p.kind {
        BlockKind::Text => Block::Text { text: p.text.clone() },
        BlockKind::Thinking => Block::Thinking { text: p.text.clone(), summarized: false },
        BlockKind::ToolUse => {
            let name = p.tool.clone().unwrap_or_default();
            // A call's input streams as partial JSON: its summary waits for the whole of it.
            let summary = if p.done { tool_summary(&name, &p.text) } else { String::new() };
            Block::ToolCall { id: p.tool_id.clone().unwrap_or_default(), name, input_json: p.text.clone(), summary, result: None }
        }
    }
}

/// A row with nothing of the reader's on it yet: no time, no bookmark, no fold opened, no match.
fn turn_row(blocks: Vec<usize>) -> TurnRow {
    TurnRow {
        time: String::new(),
        bookmarked: false,
        blocks,
        open: Vec::new(),
        lifted: Vec::new(),
        cards: Vec::new(),
        thumbs: Vec::new(),
        found: Vec::new(),
        sender: None,
        shots: Vec::new(),
    }
}
