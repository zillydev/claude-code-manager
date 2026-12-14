//! One-line previews of a Claude session's messages for views that do not open it: bookmarks, branch points and the
//! turn a global find hit lands on, each as its transcript shows it (a command as `/name args`).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use uuid::Uuid;

use crate::session::display::{strip_ansi, UserText};
use crate::session::event::{Block, Event, MessageContent, UserBlock};
use crate::session::local_command;
use crate::session::parse::parse_file;
use crate::store::{one_line_truncated, pick_tool, tool_line, MessagePreview, PreviewRole, ToolPreview};

/// One-line previews for specific message uuids in one session file, parsed once: those that resolve to a
/// non-empty text turn. Labels fork/copy branch points in the lineage tree.
pub(in crate::store) fn message_snippets(path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, String> {
    let mut out = HashMap::new();
    if wanted.is_empty() {
        return out;
    }
    let outcome = match parse_file(path) {
        Ok(o) => o,
        Err(_) => return out,
    };
    for ev in &outcome.events {
        let id = match ev.uuid() {
            Some(id) => id,
            None => continue,
        };
        if !wanted.contains(&id) || out.contains_key(&id) {
            continue;
        }
        if let Some(text) = preview_text(ev) {
            let line = one_line_truncated(&text, 60);
            if !line.is_empty() {
                out.insert(id, line);
            }
        }
    }
    out
}

/// [`message_snippets`] plus each message's timestamp — for views that show a
/// preview with its time without opening the session (the bookmark browser).
pub(in crate::store) fn message_previews(path: &Path, wanted: &HashSet<Uuid>) -> HashMap<Uuid, MessagePreview> {
    let mut out = HashMap::new();
    if wanted.is_empty() {
        return out;
    }
    let outcome = match parse_file(path) {
        Ok(o) => o,
        Err(_) => return out,
    };
    for (i, ev) in outcome.events.iter().enumerate() {
        let Some(id) = ev.uuid() else { continue };
        if !wanted.contains(&id) || out.contains_key(&id) {
            continue;
        }
        if let Some((text, tool, role)) = preview_for_turn(&outcome.events, i) {
            let line = one_line_truncated(&text, 60);
            if !line.is_empty() {
                out.insert(id, MessagePreview { snippet: line, ts: ev.timestamp(), tool, role: Some(role) });
            }
        }
    }
    out
}

/// What a turn-level consumer needs from the reply anchored at `events[i]`: its texts, tool calls and first
/// thinking snippet. Walks over interleaved tool results and attachments, stopping at a real user prompt.
pub(super) struct TurnScan {
    pub(super) texts: Vec<String>,
    pub(super) tools: Vec<ToolPreview>,
    pub(super) thinking: Option<String>,
}

pub(super) fn turn_scan(events: &[Event], i: usize) -> TurnScan {
    let mut scan = TurnScan { texts: Vec::new(), tools: Vec::new(), thinking: None };
    // A user head is its own single-event turn.
    if let Event::User(_) = &events[i] {
        if let Some(t) = preview_text(&events[i]) {
            scan.texts.push(t);
        }
        return scan;
    }
    if !matches!(events[i], Event::Assistant(_)) {
        return scan;
    }
    for ev in events[i..].iter() {
        match ev {
            Event::Assistant(a) => {
                for b in &a.message.content {
                    match b {
                        Block::Text { text } if !text.trim().is_empty() => {
                            scan.texts.push(strip_ansi(text).into_owned());
                        }
                        Block::ToolUse { name, input, .. } => scan.tools.push(ToolPreview {
                            name: name.clone(),
                            summary: crate::session::display::tool_input_summary(name, input),
                        }),
                        Block::Thinking { thinking: th, .. }
                            if scan.thinking.is_none() && !th.trim().is_empty() =>
                        {
                            scan.thinking = Some(th.trim().to_string());
                        }
                        _ => {}
                    }
                }
            }
            Event::User(u) => {
                let pure_result = matches!(
                    &u.message.content,
                    MessageContent::Blocks(bs)
                        if !bs.is_empty()
                            && bs.iter().all(|b| matches!(b, UserBlock::ToolResult { .. }))
                );
                if !pure_result {
                    break; // a real prompt ends the reply
                }
            }
            _ => {} // attachments/system interleave within a reply
        }
    }
    scan
}

/// Label for a turn with no matched text: first text, else thinking, else a tool call —
/// the one named by `prefer` (a `tool:` filter) when present, else the first.
pub(super) fn preview_from_scan(scan: &TurnScan, prefer: Option<&str>) -> Option<(String, Option<ToolPreview>)> {
    if let Some(t) = scan.texts.first().or(scan.thinking.as_ref()) {
        return Some((t.clone(), None));
    }
    let call = pick_tool(&scan.tools, prefer)?;
    Some((tool_line(call), Some(call.clone())))
}

/// Preview for the REPLY anchored at `events[i]` — see [`turn_scan`] — and who wrote it (a scan reads the reply).
fn preview_for_turn(events: &[Event], i: usize) -> Option<(String, Option<ToolPreview>, PreviewRole)> {
    if let Some(t) = preview_text(&events[i]) {
        // A local command's `system` line is what the user typed, as its user echo is.
        let role = match events[i] {
            Event::User(_) | Event::System(_) => PreviewRole::User,
            _ => PreviewRole::Assistant,
        };
        return Some((t, None, role));
    }
    preview_from_scan(&turn_scan(events, i), None).map(|(t, tool)| (t, tool, PreviewRole::Assistant))
}

/// A user line's text as its turn shows it: a peer message is its sender and body, never its preamble.
pub(super) fn shown_text(s: &str) -> Cow<'_, str> {
    match crate::session::display::parse_peer_message(s) {
        Some(p) => Cow::Owned(format!("{}: {}", p.from, p.body)),
        None => strip_ansi(s),
    }
}

/// A slash-command echo's `/name args`, as its turn shows it.
fn echo_label(text: &str) -> Option<String> {
    match crate::session::display::classify_user_text(text) {
        UserText::Command(label) => Some(label),
        _ => None,
    }
}

fn preview_text(ev: &Event) -> Option<String> {
    match ev {
        Event::User(u) => match &u.message.content {
            MessageContent::Text(t) => Some(echo_label(t).unwrap_or_else(|| shown_text(t).into_owned())),
            MessageContent::Blocks(bs) => bs.iter().find_map(|b| match b {
                UserBlock::Text { text } => Some(echo_label(text).unwrap_or_else(|| strip_ansi(text).into_owned())),
                _ => None,
            }),
        },
        Event::System(s) if s.subtype.as_deref() == Some("local_command") => local_command::command(&s.content),
        Event::Assistant(a) => a.message.content.iter().find_map(|b| match b {
            Block::Text { text } => Some(strip_ansi(text).into_owned()),
            _ => None,
        }),
        _ => None,
    }
}
