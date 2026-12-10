//! The `description` a regenerated title is asked with: the session's own main-chain turns (a fork's after its
//! boundary) as its opening request, its newest typed requests and the head of its last reply, within what Claude reads.
//!
//! ```text
//! Opening request: <first typed prompt>
//!
//! Latest requests:
//! - <newest typed prompts, oldest first>
//!
//! Latest reply: <head of the last assistant text>
//! ```

use super::{UserLine, one_line};
use crate::backend::transcript::{Block, Turn, TurnKind};
use crate::session::Provider;

/// Characters Claude reads of a description: it keeps the head and cuts the rest.
pub const SLICE_MAX: usize = 2000;
/// Characters of one request, the opening one included.
pub const REQUEST_MAX: usize = 300;
/// Characters of conversation under which Claude names nothing (`{title: null}`), so it is not asked.
pub const SLICE_MIN: usize = 10;
/// Room the latest requests leave for the reply when there is one.
const REPLY_ROOM: usize = 300;

const OPENING: &str = "Opening request: ";
const LATEST: &str = "\n\nLatest requests:";
const ITEM: &str = "\n- ";
const REPLY: &str = "\n\nLatest reply: ";

/// The description for `turns` of a `provider` session cut from its parent after message `fork_boundary`, or `None`
/// when its own conversation holds fewer than `SLICE_MIN` characters to name it by.
pub fn title_slice(provider: Provider, turns: &[Turn], fork_boundary: Option<&str>) -> Option<String> {
    let own = own_turns(turns, fork_boundary);
    let prompts: Vec<String> = own
        .iter()
        .filter_map(|t| match &t.kind {
            TurnKind::User { text, .. } => UserLine::classify(provider, text).typed().map(one_line),
            _ => None,
        })
        .filter(|p| !p.is_empty())
        .collect();
    let reply = own.iter().rev().find_map(|t| reply_text(&t.kind)).unwrap_or_default();
    let said: usize = prompts.iter().map(|p| p.chars().count()).sum::<usize>() + reply.chars().count();
    if said < SLICE_MIN {
        return None;
    }

    let mut out = String::new();
    if let Some((first, rest)) = prompts.split_first() {
        out.push_str(OPENING);
        out.push_str(&cut(first, REQUEST_MAX));
        let reserve = if reply.is_empty() { 0 } else { REPLY.len() + REPLY_ROOM };
        let mut room = SLICE_MAX.saturating_sub(len(&out) + LATEST.len() + reserve);
        let mut latest: Vec<String> = Vec::new();
        for prompt in rest.iter().rev() {
            let item = cut(prompt, REQUEST_MAX);
            let needs = ITEM.len() + len(&item);
            if needs > room {
                break;
            }
            room -= needs;
            latest.push(item);
        }
        if !latest.is_empty() {
            out.push_str(LATEST);
            latest.iter().rev().for_each(|item| {
                out.push_str(ITEM);
                out.push_str(item);
            });
        }
    }
    if !reply.is_empty() {
        let head = if out.is_empty() { REPLY.trim_start() } else { REPLY };
        let room = SLICE_MAX.saturating_sub(len(&out) + len(head));
        if room > 0 {
            out.push_str(head);
            out.push_str(&cut(&reply, room));
        }
    }
    Some(out)
}

/// The turns after the one holding `boundary`; all of them when there is none or it is not among them (a Codex fork
/// reads its parent's turns from the parent's file, so its own file starts at the fork).
fn own_turns<'t>(turns: &'t [Turn], boundary: Option<&str>) -> &'t [Turn] {
    let at = boundary.and_then(|b| turns.iter().position(|t| t.uuid == b || t.uuids.iter().any(|u| u == b)));
    at.map_or(turns, |at| &turns[at + 1..])
}

/// A reply's text blocks on one line; never its thinking or tool calls.
fn reply_text(kind: &TurnKind) -> Option<String> {
    let TurnKind::Assistant { blocks, .. } = kind else { return None };
    let text: Vec<&str> = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    Some(one_line(&text.join(" "))).filter(|t| !t.is_empty())
}

fn len(s: &str) -> usize {
    s.chars().count()
}

/// `s` cut to `max` characters, the last a `…` when cut.
fn cut(s: &str, max: usize) -> String {
    if len(s) <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests;
