//! One transcript row from its model and the row context: the turn's own builder by kind, or a fork row. Pure of the
//! window's state, so the same call rebuilds a turn anywhere.

use ccm_domain::backend::transcript::{Turn, TurnKind};
use rune::{El, col};

use super::ctx::RowCtx;
use super::embed::Embed;
use super::notes::{self, Peer};
use super::{reply, user};
use crate::state::transcript::{Gap, Row, RowKind};
use crate::tokens::{Chat, size};

/// What row `row` of `turn` draws; `embed` builds the diffs its cards hold and the actions its head shows.
pub fn build(row: &Row, turn: &Turn, cx: &RowCtx, embed: &dyn Embed) -> El {
    let RowKind::Turn(tr) = &row.kind else {
        return match &row.kind {
            RowKind::Forks(chips) => notes::forks(chips, cx),
            RowKind::Origin { parent, label, listed, says, .. } => notes::origin(parent, label, *listed, *says, cx),
            RowKind::Live(live) => super::live::row(row, live, cx, embed),
            RowKind::Turn(_) => col(),
        };
    };
    match &turn.kind {
        TurnKind::User { text, .. } => user::prompt(row, tr, text, cx, embed),
        TurnKind::Assistant { model, effort, blocks, .. } => {
            let body = reply::body(row, tr, blocks, 0, cx, embed);
            reply::reply(row, tr, model.as_deref(), effort.as_deref(), body, cx, embed)
        }
        TurnKind::Command { command, output } => user::command(row, tr, command, output.as_deref(), cx, embed),
        TurnKind::Bash { command, output, stderr } => user::bash(row, tr, command, output.as_deref(), stderr.as_deref(), cx),
        TurnKind::System { text } => notes::system(tr, text, cx),
        TurnKind::TaskNotification { text, status, summary } => notes::task(row, tr, text, status.as_deref(), summary.as_deref(), cx),
        TurnKind::PeerMessage { kind, from, color, tag, text } => {
            let from = tr.sender.as_deref().unwrap_or(from);
            let msg = Peer { kind: *kind, from, color: color.as_deref(), tag: tag.as_deref(), text };
            notes::peer(row, tr, msg, cx)
        }
        TurnKind::ApiError { text } => notes::api_error(tr, text, cx),
        TurnKind::Interrupted => notes::interrupted(cx),
        TurnKind::Compaction { messages_before, summary } => notes::compaction(row, tr, *messages_before, summary.as_deref(), cx),
    }
}

/// The space above a row.
pub fn gap(gap: Gap, c: &Chat) -> f32 {
    match gap {
        Gap::None => size::ZERO,
        Gap::Row => c.row,
        Gap::Divider => c.divider,
        Gap::Stacked => c.stacked,
        Gap::Tucked => c.tucked,
    }
}
