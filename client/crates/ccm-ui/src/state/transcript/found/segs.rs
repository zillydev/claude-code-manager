//! Every piece of text a turn's row draws that find searches, in the order the row draws them, as the row builders
//! draw it: what a prompt, reply, command, note or card shows under the mode, with the tool calls' bodies only when the
//! bar's tools toggle is on. Each piece names the folds that hide it, which find opens while its active match is there.

use ccm_domain::ansi;
use ccm_domain::appearance::Mode;
use ccm_domain::backend::transcript::{Block, Turn, TurnKind};

use super::super::folds::Part;
use super::super::parts::TurnParts;
use super::super::rows::drawn_blocks;
use crate::transcript::cards::Field as CardField;
use crate::transcript::command;
use crate::transcript::find::{Field, SegId, Text};
use crate::transcript::inline::paragraphs;
use crate::transcript::insight::{Segment, split};
use crate::transcript::{peer_opens, task_report};

/// One piece: where it draws, its text, and the parts of its block find opens to show it.
#[derive(Clone, Debug)]
pub struct Seg {
    pub id: SegId,
    pub text: Text,
    pub reveal: &'static [Part],
}

const CARD: &[Part] = &[Part::Input, Part::Output, Part::Changes];
const BODY: &[Part] = &[Part::Body];
const THINKING: &[Part] = &[Part::Thinking];

/// `turn`'s pieces under `mode` (`parts` its cards); a call's name and an answered question always, its summary and
/// bodies only with `tools`.
pub fn segments(turn: &Turn, mode: &Mode, parts: Option<&TurnParts>, tools: bool) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut put = |block: Option<usize>, field: Field, doc: usize, text: Text, reveal: &'static [Part]| {
        out.push(Seg { id: SegId { block, field, doc }, text, reveal });
    };
    let plain = |s: &str| Text::Plain(s.to_owned());
    match &turn.kind {
        TurnKind::User { text, .. } => put(None, Field::User, 0, plain(text), &[]),
        TurnKind::Command { command, output } => {
            put(None, Field::Command, 0, plain(command), &[]);
            if let Some(out) = command::output(command, output.as_deref()) {
                let text = if ansi::has_escapes(out) { Text::Plain(ansi::strip(out)) } else { Text::markdown(out) };
                put(None, Field::Output, 0, text, BODY);
            }
        }
        // A `!` command's output is not searched, only the command.
        TurnKind::Bash { command, .. } if !command.trim().is_empty() => put(None, Field::Command, 0, plain(command), &[]),
        TurnKind::System { text } => put(None, Field::System, 0, plain(text.trim()), &[]),
        TurnKind::TaskNotification { text, summary, .. } => {
            put(None, Field::TaskSummary, 0, Text::Plain(ansi::strip(summary.as_deref().unwrap_or_default())), &[]);
            let result = text.trim();
            if tools && !result.is_empty() {
                let text = if task_report(summary.as_deref()) { Text::markdown(result) } else { Text::Plain(ansi::strip(result)) };
                put(None, Field::TaskResult, 0, text, BODY);
            }
        }
        TurnKind::Compaction { summary: Some(s), .. } if !s.trim().is_empty() => put(None, Field::Summary, 0, plain(s.trim()), BODY),
        TurnKind::PeerMessage { from, text, .. } => {
            let from = parts.and_then(|p| p.sender.as_deref()).unwrap_or(from);
            put(None, Field::PeerFrom, 0, Text::Plain(format!("← {from}")), &[]);
            let body = text.trim();
            if peer_opens(body) {
                put(None, Field::PeerBody, 0, Text::markdown(body), BODY);
            } else {
                put(None, Field::PeerBody, 0, plain(body), &[]);
            }
        }
        TurnKind::Assistant { blocks, .. } => {
            for b in drawn_blocks(mode, parts, blocks) {
                let at = Some(b);
                match blocks.get(b) {
                    Some(Block::Text { text }) => {
                        for (doc, piece) in split(text).into_iter().enumerate() {
                            let (Segment::Markdown(src) | Segment::Insight(src)) = piece;
                            put(at, Field::Reply, doc, Text::markdown(&src), &[]);
                        }
                    }
                    Some(Block::Thinking { text, .. }) => put(at, Field::Thinking, 0, Text::markdown(text.trim()), THINKING),
                    Some(Block::Narration { text }) => {
                        let text = paragraphs(text.trim()).map_or_else(|| Text::markdown(text.trim()), |inline| Text::Plain(inline.text));
                        put(at, Field::Narration, 0, text, &[]);
                    }
                    Some(Block::ToolCall { .. }) => {
                        let Some(card) = parts.and_then(|p| p.card(b)) else { continue };
                        for (field, drawn) in card.segments() {
                            let shown = matches!(field, CardField::Name | CardField::Answer);
                            if shown || tools {
                                put(at, Field::Card(field), 0, Text::from(drawn), if shown { &[] } else { CARD });
                            }
                        }
                    }
                    None => {}
                }
            }
        }
        TurnKind::Bash { .. } | TurnKind::Compaction { .. } | TurnKind::ApiError { .. } | TurnKind::Interrupted => {}
    }
    out
}
