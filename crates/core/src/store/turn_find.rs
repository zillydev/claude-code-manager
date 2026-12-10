//! Global find and message previews over rendered turns, for the providers whose files are read whole into a render
//! (Antigravity's bookmarks, every Codex search): a turn is found by any message uuid it covers.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::session::render::{RenderedBlock, RenderedTurn};
use crate::store::{
    one_line_truncated, pick_tool, snippet_excerpts, tool_line, Hits, MessageFilters, MessageHit, MessagePreview, PreviewRole, ToolPreview,
};

/// What a turn says, for search and previews: who said it, its texts, its calls, its reasoning.
pub(crate) struct Said<'a> {
    pub role: &'static str,
    pub texts: Vec<&'a str>,
    pub tools: Vec<ToolPreview>,
    pub thinking: Option<&'a str>,
}

fn said(turn: &RenderedTurn) -> Option<Said<'_>> {
    Some(match turn {
        RenderedTurn::User { text, .. } => Said { role: "user", texts: vec![text.as_str()], tools: Vec::new(), thinking: None },
        RenderedTurn::Command { command, .. } => Said { role: "user", texts: vec![command.as_str()], tools: Vec::new(), thinking: None },
        RenderedTurn::Assistant { blocks, .. } => {
            let mut s = Said { role: "assistant", texts: Vec::new(), tools: Vec::new(), thinking: None };
            for block in blocks {
                match block {
                    RenderedBlock::Text { text } if !text.trim().is_empty() => s.texts.push(text),
                    RenderedBlock::ThinkingSummary { text } | RenderedBlock::Narration { text } if s.thinking.is_none() => {
                        s.thinking = Some(text)
                    }
                    RenderedBlock::ToolCall { name, input_summary, .. } => {
                        s.tools.push(ToolPreview { name: name.clone(), summary: input_summary.clone() })
                    }
                    _ => {}
                }
            }
            s
        }
        _ => return None,
    })
}

/// Apply the message filters to one message. `whole_turn` is the bookmarked path, where a message
/// with nothing to quote is still a result: the bookmark has to show up.
pub(crate) fn hit(
    session_id: Uuid,
    uuid: Uuid,
    ts: Option<i64>,
    said: &Said<'_>,
    query_lower: &str,
    f: &MessageFilters,
    whole_turn: bool,
) -> Option<MessageHit> {
    if f.role.as_deref().is_some_and(|want| want != said.role) {
        return None;
    }
    if f.after.is_some_and(|after| ts.is_none_or(|x| x < after)) || f.before.is_some_and(|before| ts.is_none_or(|x| x >= before)) {
        return None;
    }
    if let Some(tool) = &f.tool {
        if !said.tools.iter().any(|t| t.name.eq_ignore_ascii_case(tool)) {
            return None;
        }
    }
    if f.has_link && !said.texts.iter().any(|t| t.contains("http://") || t.contains("https://")) {
        return None;
    }
    let ((snippet, match_count), tool) = if query_lower.is_empty() {
        match said.texts.first().copied().or(said.thinking.filter(|_| whole_turn)) {
            Some(text) => (snippet_excerpts(text, ""), None),
            None => match pick_tool(&said.tools, f.tool.as_deref()) {
                Some(call) => ((tool_line(call), 0), Some(call.clone())),
                None if whole_turn => (("(no text)".to_string(), 0), None),
                None => return None,
            },
        }
    } else if said.texts.iter().any(|t| t.to_lowercase().contains(query_lower)) {
        (snippet_excerpts(&said.texts.join("\n"), query_lower), None)
    } else {
        return None;
    };
    Some(MessageHit { session_id, uuid: Some(uuid), role: said.role.to_string(), ts, snippet, match_count, tool })
}

/// Every hit among `turns`, each named by the first uuid it covers; with `only` (a session's bookmarks) just the
/// turns holding one of those, named by it, the whole turn a result. `false` once the page is full.
pub(crate) fn search(
    session_id: Uuid,
    turns: &[RenderedTurn],
    only: Option<&[Uuid]>,
    f: &MessageFilters,
    query_lower: &str,
    hits: &mut Hits<'_>,
) -> bool {
    for turn in turns {
        let mut uuids = turn.uuids().iter().filter_map(|u| Uuid::parse_str(u).ok());
        let uuid = match only {
            Some(only) => uuids.find(|u| only.contains(u)),
            None => uuids.next(),
        };
        let (Some(uuid), Some(said)) = (uuid, said(turn)) else {
            continue;
        };
        let ts = turn.timestamp().map(|t| t.timestamp());
        let Some(found) = hit(session_id, uuid, ts, &said, query_lower, f, only.is_some()) else {
            continue;
        };
        if !hits.push(found) {
            return false;
        }
    }
    true
}

/// A turn's one-line label: its text, else its reasoning, else the first call it made.
fn label(turn: &RenderedTurn) -> Option<(String, Option<ToolPreview>)> {
    if let RenderedTurn::TaskNotification { summary, .. } = turn {
        return Some((summary.clone(), None));
    }
    let said = said(turn)?;
    if let Some(text) = said.texts.first().copied().or(said.thinking) {
        return Some((text.to_string(), None));
    }
    let call = said.tools.first()?;
    Some((tool_line(call), Some(call.clone())))
}

/// Previews of the turns holding `wanted`, each keyed by the uuid that was asked for, and whether the transcript
/// shows that turn.
pub(crate) fn previews(turns: &[RenderedTurn], wanted: &HashSet<Uuid>) -> HashMap<Uuid, (MessagePreview, bool)> {
    let mut out = HashMap::new();
    for turn in turns {
        let asked: Vec<Uuid> = turn.uuids().iter().filter_map(|u| Uuid::parse_str(u).ok()).filter(|u| wanted.contains(u)).collect();
        if asked.is_empty() {
            continue;
        }
        let Some((text, tool)) = label(turn) else {
            continue;
        };
        let snippet = one_line_truncated(&text, 60);
        if snippet.is_empty() {
            continue;
        }
        let shown = matches!(turn, RenderedTurn::User { .. } | RenderedTurn::Assistant { .. } | RenderedTurn::Command { .. });
        let role = match turn {
            RenderedTurn::User { .. } => Some(PreviewRole::User),
            RenderedTurn::Assistant { .. } => Some(PreviewRole::Assistant),
            _ => None,
        };
        for uuid in asked {
            let preview = MessagePreview { snippet: snippet.clone(), ts: turn.timestamp(), tool: tool.clone(), role };
            out.entry(uuid).or_insert((preview, shown));
        }
    }
    out
}
