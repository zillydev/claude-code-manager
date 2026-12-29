//! claude-code-manager-core's rendered turns as the domain's `Turn`s. A compaction's summary (Claude's
//! `isCompactSummary` line, Agy's checkpoint text) folds into the divider before it, a command's output into its
//! command, and a reply's next line into the reply, the same joins core makes, so a full render and a tail agree.

use std::collections::HashSet;

use ccm_domain::backend::chat::ImageAttachment;
use ccm_domain::backend::transcript::{
    Block, EffortUsage, FileChange, FileChanges, Hunk, ModelUsage, PeerKind, ToolResult, ToolTokens, Turn, TurnKind, TurnStats,
};
use claude_code_manager_core::session::display;
use claude_code_manager_core::session::event::Event;
use claude_code_manager_core::session::file_changes;
use claude_code_manager_core::session::reader::call_summary;
use claude_code_manager_core::session::render::tool_tokens::{CallPayload, StepMeta, attribute_step};
use claude_code_manager_core::session::render::{RenderedBlock, RenderedImage, RenderedTurn, SessionStats, ToolResultUpdate};
use claude_code_manager_core::session::tree;

/// The uuids of Claude's compaction summary lines among `events`.
pub(super) fn compact_summaries(events: &[Event]) -> HashSet<String> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::User(u) if u.is_compact_summary == Some(true) => u.uuid.map(|u| u.to_string()),
            _ => None,
        })
        .collect()
}

/// Every turn of a render, joined.
pub(super) fn map_all(rendered: &[RenderedTurn], compact: &HashSet<String>) -> Vec<Turn> {
    let mut turns = Vec::with_capacity(rendered.len());
    let mut last_step = None;
    for t in rendered {
        push_with_step(&mut turns, &mut last_step, t, compact);
    }
    turns
}

/// The step metadata of `t` when it is an assistant turn.
pub(super) fn step_meta(t: &RenderedTurn) -> Option<StepMeta> {
    match t {
        RenderedTurn::Assistant { step_meta, .. } => Some(step_meta.clone()),
        _ => None,
    }
}

/// Appends `t` to `turns`, joining it into the last turn where it continues that one and updating `last_step`.
pub(super) fn push_with_step(turns: &mut Vec<Turn>, last_step: &mut Option<StepMeta>, t: &RenderedTurn, compact: &HashSet<String>) {
    match t {
        // An output whose command is not the turn before draws nothing, as in core.
        RenderedTurn::CommandOutput { parent, text, uuids, .. } => {
            if let Some(Turn { uuids: had, kind: TurnKind::Command { output: output @ None, .. }, .. }) = turns.last_mut()
                && had.first() == Some(parent)
            {
                *output = Some(text.clone());
                had.extend(uuids.iter().cloned());
            }
        }
        // A `!` command's output read in a later batch than the command: the full render makes the two lines one turn.
        RenderedTurn::Bash { command: None, stdout, stderr, uuids, .. } if awaits_output(turns.last()) => {
            if let Some(Turn { uuids: had, kind: TurnKind::Bash { output, stderr: err, .. }, .. }) = turns.last_mut() {
                (*output, *err) = (printed(stdout), printed(stderr));
                had.extend(uuids.iter().cloned());
            }
        }
        RenderedTurn::Summary { timestamp, content } => {
            if !fold_summary(turns, content, None, timestamp.map(|t| t.timestamp_millis())) {
                turns.push(bare(
                    String::new(),
                    Vec::new(),
                    timestamp.map(|t| t.timestamp_millis()),
                    TurnKind::System { text: content.clone() },
                ));
                *last_step = None;
            }
        }
        RenderedTurn::User { uuid, text, timestamp, .. }
            if compact.contains(uuid) && fold_summary(turns, text, Some(uuid), timestamp.map(|t| t.timestamp_millis())) => {}
        t => {
            let next_step = step_meta(t);
            let turn = turn(t);
            match turns.last_mut() {
                Some(last) if is_reply(last) && is_reply(&turn) => continue_reply(last, last_step, turn, next_step),
                _ => {
                    turns.push(turn);
                    *last_step = next_step;
                }
            }
        }
    }
}

/// Folds the lines at the head of a tail batch that only answer calls into `turns`' last reply, as a full render does:
/// they join its uuids and carry its fork cut, which the batch's own render cannot do without the reply in it. A result
/// answers any of the reply's calls (parallel calls each hang their result off their own line), and a hook or context
/// line between them shows in no turn.
pub(super) fn fold_leading_results(turns: &mut [Turn], events: &[Event]) {
    let Some(last) = turns.last_mut().filter(|t| is_reply(t)) else { return };
    for e in events {
        let Some(uuid) = e.uuid() else { continue };
        if e.is_sidechain() || tree::starts_turn(e) {
            return;
        }
        if !e.is_tool_results_only() {
            continue;
        }
        if !e.parent_uuid().is_some_and(|p| last.uuids.contains(&p.to_string())) {
            return;
        }
        last.uuids.push(uuid.to_string());
        last.fork_uuid = Some(uuid.to_string());
    }
}

/// A `!` command still on its one line, which its output line joins.
fn awaits_output(turn: Option<&Turn>) -> bool {
    matches!(turn, Some(Turn { uuids, kind: TurnKind::Bash { output: None, stderr: None, .. }, .. }) if uuids.len() == 1)
}

fn is_reply(t: &Turn) -> bool {
    matches!(t.kind, TurnKind::Assistant { .. })
}

/// Puts a compaction's summary into the divider just before it, which then stands for the summary's line.
fn fold_summary(turns: &mut [Turn], text: &str, uuid: Option<&str>, at_ms: Option<i64>) -> bool {
    let Some(last) = turns.last_mut() else { return false };
    let TurnKind::Compaction { summary: summary @ None, .. } = &mut last.kind else { return false };
    *summary = Some(text.to_owned());
    if let Some(uuid) = uuid {
        last.uuid = uuid.to_owned();
        last.uuids = vec![uuid.to_owned()];
        last.fork_uuid = Some(uuid.to_owned());
    }
    last.at_ms = last.at_ms.or(at_ms);
    true
}

/// `next`'s blocks and lines carry on the reply `last`: the head stays, the fork cut moves to `next`'s last line.
pub(super) fn continue_reply(last: &mut Turn, last_step: &mut Option<StepMeta>, next: Turn, next_step: Option<StepMeta>) {
    let Turn { uuids, message_ids, fork_uuid, kind, .. } = next;
    let (
        TurnKind::Assistant { model, effort, fast, blocks, context_tokens, block_times },
        TurnKind::Assistant { model: m2, effort: e2, fast: f2, blocks: b2, context_tokens: c2, block_times: bt2 },
    ) = (&mut last.kind, kind)
    else {
        return;
    };
    let last_len = blocks.len();
    let same_message = last.message_ids.last().is_some() && last.message_ids.last() == message_ids.first();
    if !block_times.is_empty() || !bt2.is_empty() {
        block_times.resize(blocks.len(), None);
        let next_len = b2.len();
        block_times.extend(bt2);
        block_times.resize(blocks.len() + next_len, None);
    }
    blocks.extend(b2);
    if let (Some(step), Some(sm2)) = (last_step.as_mut(), next_step)
        // A step nothing measured keeps what its own render said.
        && let Some((range, Some(delta))) = step.merge(last_len, same_message, sm2)
        && let Some(slice) = blocks.get_mut(range)
    {
        attribute_domain_blocks(slice, delta);
    }
    if c2.is_some() {
        *context_tokens = c2;
    }
    if model.is_none() {
        *model = m2;
    }
    if effort.is_none() {
        *effort = e2;
    }
    if fast.is_none() {
        *fast = f2;
    }
    last.uuids.extend(uuids);
    last.message_ids.extend(message_ids);
    if fork_uuid.is_some() {
        last.fork_uuid = fork_uuid;
    }
}

fn attribute_domain_blocks(blocks: &mut [Block], delta: u64) {
    let mut prose_bytes = 0usize;
    let mut indices = Vec::new();
    let mut payloads = Vec::new();
    for (idx, block) in blocks.iter().enumerate() {
        match block {
            Block::Text { text } => prose_bytes = prose_bytes.saturating_add(text.len()),
            Block::ToolCall { input_json, result, .. } => {
                indices.push(idx);
                payloads.push(CallPayload {
                    has_result: result.is_some(),
                    input_bytes: input_json.len(),
                    result_bytes: result.as_ref().map_or(0, |r| r.text.len()),
                    images: result.as_ref().map_or(0, |r| r.images.len()),
                });
            }
            Block::Thinking { .. } | Block::Narration { .. } => {}
        }
    }
    if indices.is_empty() {
        return;
    }
    let attributed = attribute_step(&payloads, prose_bytes, Some(delta));
    for (idx, tokens) in indices.into_iter().zip(attributed) {
        if let Block::ToolCall { context_tokens, .. } = &mut blocks[idx] {
            *context_tokens = tokens.map(|t| ToolTokens { tokens: t.tokens, exact: t.exact });
        }
    }
}

fn bare(uuid: String, uuids: Vec<String>, at_ms: Option<i64>, kind: TurnKind) -> Turn {
    Turn { uuid, uuids, sent_as: None, merged_uuids: Vec::new(), message_ids: Vec::new(), fork_uuid: None, at_ms, kind }
}

/// A one-line turn's uuids: its own, when it has one.
fn own(uuid: &str) -> Vec<String> {
    Some(uuid.to_owned()).filter(|u| !u.is_empty()).into_iter().collect()
}

/// The head of a turn with no uuid of its own: its first line's.
fn head(uuids: &[String]) -> String {
    uuids.first().cloned().unwrap_or_default()
}

fn turn(t: &RenderedTurn) -> Turn {
    let at_ms = t.timestamp().map(|t| t.timestamp_millis());
    match t {
        RenderedTurn::User { text, images, uuid, fork_uuid, uuids, sent_as, merged_uuids, .. } => Turn {
            uuid: uuid.clone(),
            uuids: uuids.clone(),
            sent_as: sent_as.clone(),
            merged_uuids: merged_uuids.clone(),
            message_ids: Vec::new(),
            fork_uuid: Some(fork_uuid.clone()).filter(|f| !f.is_empty()),
            at_ms,
            kind: TurnKind::User { text: text.clone(), images: self::images(images) },
        },
        RenderedTurn::Assistant {
            model, effort, fast, blocks, uuid, fork_uuid, uuids, message_ids, context_tokens, block_times, ..
        } => Turn {
            uuid: uuid.clone(),
            uuids: uuids.clone(),
            sent_as: None,
            merged_uuids: Vec::new(),
            message_ids: message_ids.clone(),
            fork_uuid: Some(fork_uuid.clone()).filter(|f| !f.is_empty()),
            at_ms,
            kind: TurnKind::Assistant {
                model: model.clone(),
                effort: effort.clone(),
                fast: *fast,
                blocks: blocks.iter().map(block).collect(),
                context_tokens: *context_tokens,
                block_times: block_times.iter().map(|t| t.map(|dt| dt.timestamp_millis())).collect(),
            },
        },
        RenderedTurn::Command { command, uuids, output, .. } => {
            bare(head(uuids), uuids.clone(), at_ms, TurnKind::Command { command: command.clone(), output: output.clone() })
        }
        RenderedTurn::Bash { command, stdout, stderr, uuids, .. } => bare(
            head(uuids),
            uuids.clone(),
            at_ms,
            TurnKind::Bash { command: command.clone().unwrap_or_default(), output: printed(stdout), stderr: printed(stderr) },
        ),
        RenderedTurn::System { content, .. } | RenderedTurn::Summary { content, .. } => {
            bare(String::new(), Vec::new(), at_ms, TurnKind::System { text: content.clone() })
        }
        RenderedTurn::TaskNotification { uuid, status, summary, result, .. } => {
            let kind = TurnKind::TaskNotification { text: result.clone(), status: printed(status), summary: printed(summary) };
            bare(uuid.clone(), own(uuid), at_ms, kind)
        }
        RenderedTurn::PeerMessage { uuid, kind, from, color, tag, body, .. } => {
            let kind = match kind {
                display::PeerKind::Teammate => PeerKind::Teammate,
                display::PeerKind::Subagent => PeerKind::Subagent,
                display::PeerKind::Session => PeerKind::Session,
            };
            let text = body.clone();
            bare(
                uuid.clone(),
                own(uuid),
                at_ms,
                TurnKind::PeerMessage { kind, from: from.clone(), color: color.clone(), tag: tag.clone(), text },
            )
        }
        RenderedTurn::ApiError { text, .. } => bare(String::new(), Vec::new(), at_ms, TurnKind::ApiError { text: text.clone() }),
        RenderedTurn::Interrupted { uuids, .. } => bare(head(uuids), uuids.clone(), at_ms, TurnKind::Interrupted),
        RenderedTurn::Compaction { messages_before } => {
            let messages_before = u32::try_from(*messages_before).unwrap_or(u32::MAX);
            bare(String::new(), Vec::new(), at_ms, TurnKind::Compaction { messages_before, summary: None })
        }
        // `push` joins outputs before they get here; one that reaches this draws as its text.
        RenderedTurn::CommandOutput { text, uuids, .. } => bare(head(uuids), uuids.clone(), at_ms, TurnKind::System { text: text.clone() }),
    }
}

/// A field core leaves empty when absent.
fn printed(s: &str) -> Option<String> {
    Some(s.to_owned()).filter(|s| !s.is_empty())
}

/// A tool call's header line from its input, by the rule core's renders use; input that is not JSON reads as a string.
pub fn tool_summary(name: &str, input_json: &str) -> String {
    // A call that streamed no input settles as `{}`, so it heads as that rather than as a quoted empty string.
    let input = if input_json.trim().is_empty() {
        serde_json::Value::Object(serde_json::Map::new())
    } else {
        serde_json::from_str(input_json).unwrap_or_else(|_| serde_json::Value::String(input_json.to_owned()))
    };
    // `call_summary` heads Codex's own calls as its rollout's transcript does, but marks a Claude or Agy command's line
    // breaks, which their settled rows do not.
    if matches!(name, "Bash" | "!" | "task" | "run_command") {
        return display::tool_input_summary(name, &input);
    }
    call_summary(name, &input)
}

fn block(b: &RenderedBlock) -> Block {
    match b {
        RenderedBlock::Text { text } => Block::Text { text: text.clone() },
        RenderedBlock::Thinking { thinking } => Block::Thinking { text: thinking.clone(), summarized: false },
        RenderedBlock::ThinkingSummary { text } => Block::Thinking { text: text.clone(), summarized: true },
        RenderedBlock::Narration { text } => Block::Narration { text: text.clone() },
        RenderedBlock::ToolCall { id, name, input_summary, input_full, result, context_tokens } => Block::ToolCall {
            id: id.clone(),
            name: name.clone(),
            input_json: input_full.to_string(),
            summary: input_summary.clone(),
            result: result.as_ref().map(|r| ToolResult {
                tool_id: id.clone(),
                text: r.text.clone(),
                is_error: r.is_error,
                images: images(&r.images),
                file_changes: r.file_changes.as_deref().map(changes),
            }),
            context_tokens: context_tokens.map(|t| ToolTokens { tokens: t.tokens, exact: t.exact }),
        },
    }
}

/// The header's and Details' figures.
pub(super) fn stats(s: &SessionStats, events: usize) -> TurnStats {
    let efforts = |m: &claude_code_manager_core::session::render::ModelUsage| {
        m.efforts.iter().map(|e| EffortUsage { effort: e.effort.clone(), lines: e.turn_count }).collect()
    };
    TurnStats {
        input_tokens: s.tokens.input + s.tokens.cache_creation + s.tokens.cache_read,
        output_tokens: s.tokens.output,
        context_tokens: s.context_tokens,
        messages: u32::try_from(events).unwrap_or(u32::MAX),
        cache_write_tokens: s.tokens.cache_creation,
        cache_read_tokens: s.tokens.cache_read,
        duration_secs: s.duration_secs.and_then(|d| u64::try_from(d).ok()),
        models: s.models.iter().map(|m| ModelUsage { model: m.model.clone(), lines: m.turn_count, efforts: efforts(m) }).collect(),
        cli_version: s.cli_version.clone(),
    }
}

pub(crate) fn result(u: &ToolResultUpdate) -> ToolResult {
    ToolResult {
        tool_id: u.tool_use_id.clone(),
        text: u.text.clone(),
        is_error: u.is_error,
        images: images(&u.images),
        file_changes: u.file_changes.as_ref().map(changes),
    }
}

fn images(images: &[RenderedImage]) -> Vec<ImageAttachment> {
    images.iter().map(|i| ImageAttachment { media_type: i.media_type.clone(), base64: i.data.clone() }).collect()
}

fn changes(c: &file_changes::FileChanges) -> FileChanges {
    let hunk = |h: &file_changes::Hunk| Hunk {
        old_start: h.old_start,
        old_lines: h.old_lines,
        new_start: h.new_start,
        new_lines: h.new_lines,
        lines: h.lines.clone(),
    };
    let file =
        |f: &file_changes::FileChange| FileChange { path: f.path.clone(), created: f.created, hunks: f.hunks.iter().map(hunk).collect() };
    FileChanges { files: c.files.iter().map(file).collect(), more: u64::try_from(c.more).unwrap_or(u64::MAX) }
}
