//! The composer's pure text rules: returned prompts joining the draft, and ↑/↓ through the session's prompts.

use crate::backend::transcript::{Turn, TurnKind};

/// `texts` back in the composer: the non-blank ones oldest first, then what it held, with a blank line between each.
pub fn return_to_box(draft: &str, texts: &[String]) -> String {
    let mut parts: Vec<&str> = texts.iter().map(String::as_str).filter(|t| !t.trim().is_empty()).collect();
    if parts.is_empty() {
        return draft.to_string();
    }
    if !draft.trim().is_empty() {
        parts.push(draft);
    }
    parts.join("\n\n")
}

/// The prompts ↑ walks, oldest first: trimmed, blanks dropped, a prompt sent twice in a row once.
pub fn history_entries<S: AsRef<str>>(prompts: impl IntoIterator<Item = S>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for prompt in prompts {
        let text = prompt.as_ref().trim();
        if !text.is_empty() && out.last().is_none_or(|last| last != text) {
            out.push(text.to_string());
        }
    }
    out
}

/// A text with when it left the queue, epoch ms: a taken-back prompt, never in the transcript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Timed {
    pub text: String,
    pub at_ms: i64,
}

/// The session's prompts and slash commands, oldest first: the transcript's, then those sent and not yet in it. Each
/// `timed` text goes before the first transcript prompt written after it, else last.
pub fn session_prompts(turns: &[Turn], pending: &[String], timed: &[Timed]) -> Vec<String> {
    let mut left: Vec<&Timed> = timed.iter().collect();
    left.sort_by_key(|t| t.at_ms);
    let mut left = left.into_iter().peekable();
    let mut out: Vec<&str> = Vec::new();
    for turn in turns {
        let text = match &turn.kind {
            TurnKind::User { text, .. } => text,
            TurnKind::Command { command, .. } => command,
            _ => continue,
        };
        while let Some(t) = left.next_if(|t| turn.at_ms.is_some_and(|at| at > t.at_ms)) {
            out.push(&t.text);
        }
        out.push(text);
    }
    out.extend(pending.iter().map(String::as_str));
    out.extend(left.map(|t| t.text.as_str()));
    history_entries(out)
}

/// Where stepping is: the entry shown and the text it put in the composer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recall {
    pub index: usize,
    pub text: String,
}

/// Which arrow key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

/// What a recall puts in the composer, and where stepping is afterwards (`None`: past the newest, an empty box).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecallStep {
    pub text: String,
    pub recall: Option<Recall>,
}

/// What ↑ or ↓ does to a composer holding `value` with the selection at byte offsets `selection`, or `None` to leave
/// the key to the text field (a selection, the caret off the first/last line, nothing to step to).
pub fn recall_step(
    dir: Direction,
    value: &str,
    selection: (usize, usize),
    entries: &[String],
    recall: Option<&Recall>,
) -> Option<RecallStep> {
    let (start, end) = selection;
    if start != end {
        return None;
    }
    // An edited recalled prompt is the user's draft: history never replaces it.
    let at = recall.filter(|r| r.text == value);
    let step =
        |index: usize| entries.get(index).map(|text| RecallStep { text: text.clone(), recall: Some(Recall { index, text: text.clone() }) });
    match dir {
        Direction::Up => {
            if value.get(..start).unwrap_or(value).contains('\n') {
                return None;
            }
            match at {
                None if value.is_empty() => step(entries.len().checked_sub(1)?),
                None => None,
                Some(r) => step(r.index.checked_sub(1)?),
            }
        }
        Direction::Down => {
            let r = at?;
            if value.get(end..).unwrap_or(value).contains('\n') {
                return None;
            }
            let index = r.index + 1;
            if index >= entries.len() { Some(RecallStep { text: String::new(), recall: None }) } else { step(index) }
        }
    }
}
