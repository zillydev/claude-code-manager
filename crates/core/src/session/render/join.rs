//! The join every render shares: a reply's next line carries on the reply, and a command's output goes into its command.

use super::tool_tokens::attribute_blocks;
use super::{RenderedBlock, RenderedTurn};

/// Appends `t`, merging an assistant turn into an assistant turn just before it: the one rule for a reply. A command's
/// output goes into its command's turn just before it, and a `!` command's output into the `!` command still waiting.
pub(crate) fn push_turn(turns: &mut Vec<RenderedTurn>, t: RenderedTurn) {
    let t = match (turns.last_mut(), t) {
        (Some(RenderedTurn::Command { uuids, output: output @ None, .. }), RenderedTurn::CommandOutput { parent, text, uuids: u2, .. })
            if uuids.first() == Some(&parent) =>
        {
            *output = Some(text);
            uuids.extend(u2);
            return;
        }
        (Some(RenderedTurn::Bash { stdout, stderr, uuids, .. }), RenderedTurn::Bash { command: None, stdout: o, stderr: e, uuids: u2, .. })
            if stdout.is_empty() && stderr.is_empty() && uuids.len() == 1 =>
        {
            (*stdout, *stderr) = (o, e);
            uuids.extend(u2);
            return;
        }
        (_, t) => t,
    };
    if !matches!((turns.last(), &t), (Some(RenderedTurn::Assistant { .. }), RenderedTurn::Assistant { .. })) {
        turns.push(t);
        return;
    }
    let last = turns.last_mut();
    let (
        Some(RenderedTurn::Assistant {
            model, effort, blocks, edit_index, fork_index, edit_uuid, fork_uuid, uuids, message_ids, context_tokens, step_meta, block_times, ..
        }),
        RenderedTurn::Assistant {
            model: m2,
            effort: e2,
            blocks: b2,
            edit_index: ei2,
            fork_index: fi2,
            edit_uuid: eu2,
            fork_uuid: fu2,
            uuids: u2,
            message_ids: ids2,
            context_tokens: c2,
            step_meta: sm2,
            block_times: bt2,
            ..
        },
    ) = (last, t)
    else {
        unreachable!("both are assistant turns")
    };
    let has_text = |bs: &[RenderedBlock]| bs.iter().any(|b| matches!(b, RenderedBlock::Text { .. }));
    if !has_text(blocks) && has_text(&b2) {
        *edit_index = ei2;
        *edit_uuid = eu2;
    }
    let last_len = blocks.len();
    let same_message = message_ids.last().is_some() && message_ids.last() == ids2.first();
    if !block_times.is_empty() || !bt2.is_empty() {
        block_times.resize(blocks.len(), None);
        let next_len = b2.len();
        block_times.extend(bt2);
        block_times.resize(blocks.len() + next_len, None);
    }
    blocks.extend(b2);
    if let Some((range, delta)) = step_meta.merge(last_len, same_message, sm2) {
        attribute_blocks(&mut blocks[range], delta);
    }
    uuids.extend(u2);
    message_ids.extend(ids2);
    *fork_index = fi2;
    *fork_uuid = fu2;
    if model.is_none() {
        *model = m2;
    }
    if effort.is_none() {
        *effort = e2;
    }
    if c2.is_some() {
        *context_tokens = c2;
    }
}
