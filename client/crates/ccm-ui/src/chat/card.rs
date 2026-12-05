//! A waiting card's words around the box (`lib/requestCard.ts` `answering`, `waitingLine`, `keysLine`): the button
//! and placeholder while it waits, the refusal for ⌃Enter, and the keys line under it. The card's moves and the early
//! draft and send-failure lines are `machines::request`'s; who asks is its `asker`.

use ccm_domain::backend::request::{Permission, PermissionKind, Question, RequestBody, RequestCard};
use ccm_domain::machines::request::{CardState, asker};

use crate::transcript::cards::pretty_name;

const ESC: &str = "Esc to stop the reply";
const NUMBERS: &str = "Shift+Tab to the card for numbers";
const BACK: &str = "Tab to go back to the box";
const PARTS: &str = "← / → for other questions · ";

/// What the composer's button and placeholder say while a card waits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answering {
    pub label: String,
    pub placeholder: String,
    /// Enter would answer: the box holds text, or a multi-select has a tick.
    pub ready: bool,
}

fn question<'a>(card: &'a RequestCard, s: &CardState) -> Option<&'a Question> {
    match &card.body {
        RequestBody::Questions { questions } => questions.get(s.part),
        RequestBody::Permission(_) => None,
    }
}

fn permission(card: &RequestCard) -> Option<&Permission> {
    match &card.body {
        RequestBody::Permission(p) => Some(p),
        RequestBody::Questions { .. } => None,
    }
}

/// The card's answering words with `box_text` in the box.
pub fn answering(card: &RequestCard, s: &CardState, box_text: &str) -> Answering {
    let typed = !box_text.trim().is_empty();
    match (permission(card), question(card, s)) {
        (Some(p), _) => {
            let placeholder = format!("Or say what {} should do instead…", asker(card));
            Answering { label: refusing(p), placeholder, ready: typed }
        }
        (None, q) => {
            let takes_text = q.is_some_and(|q| q.other.is_some());
            let ticked = q.is_some_and(|q| q.multi_select) && s.picks.get(s.part).is_some_and(|p| !p.is_empty());
            let placeholder = if takes_text { "Type your own answer…" } else { "Choose one of the options above" };
            Answering { label: "Answer".into(), placeholder: placeholder.into(), ready: (typed && takes_text) || ticked }
        }
    }
}

/// The word for the answer the box's text goes with on a permission: Claude's Deny, or the label of the option Agy
/// offers for it (its `Reject`), so the box and the card say the same.
fn refusing(p: &Permission) -> String {
    let own = p.options.iter().find(|o| o.kind == PermissionKind::RejectOnce).filter(|_| !two_way(p)).map(|o| o.label.clone());
    own.unwrap_or_else(|| "Deny".into())
}

/// What Enter does with the box's text on a permission: `denies`, or `chooses Reject` for Agy's own word.
fn with_text(p: &Permission) -> String {
    if two_way(p) { "denies".into() } else { format!("chooses {}", refusing(p)) }
}

/// Refused for ⌃Enter with text while the card waits.
pub fn waiting_line(card: &RequestCard) -> String {
    let call = |p: &Permission| if two_way(p) { "denies the call".to_owned() } else { with_text(p) };
    let what = permission(card).map_or_else(|| "answers".to_owned(), call);
    format!("{} is waiting for your answer: Enter {what} with your text, Esc stops the reply.", asker(card))
}

/// A Claude-shaped permission: Allow then Deny. Agy's carry more options, read by number.
pub fn two_way(p: &Permission) -> bool {
    matches!(p.options.iter().map(|o| o.kind).collect::<Vec<_>>().as_slice(), [PermissionKind::AllowOnce, PermissionKind::RejectOnce])
}

/// The line under the card: its keys, with `box_text` in the box, while the card has focus or not. Text in the box
/// (with the box focused) replaces the keys with what Enter does with it.
pub fn keys_line(card: &RequestCard, s: &CardState, box_text: &str, focused: bool) -> String {
    let typed = !box_text.trim().is_empty() && !focused;
    let keys = match (permission(card), question(card, s)) {
        (Some(p), _) if typed => return format!("Enter {} with your text", with_text(p)),
        (None, Some(q)) if typed && q.other.is_some() => return "Enter answers with your text".into(),
        (Some(p), _) => permission_line(p, focused),
        (None, q) => question_line(q.is_some_and(|q| q.multi_select), q.is_some_and(|q| q.other.is_some()), focused),
    };
    let parts = matches!(&card.body, RequestBody::Questions { questions } if questions.len() > 1);
    let keys = if parts { format!("{PARTS}{keys}") } else { keys };
    if focused { format!("{keys} · {BACK}") } else { keys }
}

fn permission_line(p: &Permission, focused: bool) -> String {
    match (two_way(p), p.default_deny, focused) {
        (true, false, false) => format!("Enter to allow · ↓ then Enter to deny · {NUMBERS} · {ESC}"),
        (true, false, true) => format!("Enter or 1 to allow · ↓ then Enter, or 2, to deny · {ESC}"),
        (true, true, false) => format!("Enter to deny · ↑ then Enter to allow · {ESC}"),
        (true, true, true) => format!("Enter or 2 to deny · ↑ then Enter to allow · {ESC}"),
        (false, _, false) => format!("↑ / ↓ and Enter to choose · {NUMBERS} · {ESC}"),
        (false, _, true) => format!("↑ / ↓ and Enter, or a number, to choose · {ESC}"),
    }
}

fn question_line(multi: bool, takes_text: bool, focused: bool) -> String {
    let own = if takes_text { " · type to add your own" } else { "" };
    match (multi, focused) {
        (true, false) => format!("↑ / ↓ and Space to tick, then Enter{own} · {NUMBERS} · {ESC}"),
        (true, true) => format!("↑ / ↓ and Space, or a number, to tick, then Enter{own} · {ESC}"),
        (false, false) => format!("↑ / ↓ and Enter to choose · {NUMBERS} · {ESC}"),
        (false, true) => format!("↑ / ↓ and Enter, or a number, to choose · {ESC}"),
    }
}

/// A permission card's heading: `Allow <tool>?`, an MCP tool as `server · tool`.
pub fn permission_title(p: &Permission) -> String {
    format!("Allow {}?", pretty_name(&p.tool))
}

/// Beside the heading when a subagent asked.
pub const SUBAGENT: &str = "Asked by a subagent";
/// After a two-way card's Deny row.
pub const DENY_HINT: &str = " — or type below to say what to do instead";

/// The own-answer row before anything is typed for the part.
pub const OWN_ROW: &str = "Or type your own answer in the box below";

/// The own-answer row once an answer is kept for the part.
pub fn kept_row(kept: &str) -> String {
    format!("Your answer: {kept}")
}

/// A row's key hint, its accessible label (sighted users read it on the keys line): a multi-select ticks, anything else
/// chooses; a strict permission's Allow is two keys away. A card with more than Allow and Deny (Agy's) names no key, as
/// its rows sit any number of steps away.
pub fn row_hint(card: &RequestCard, s: &CardState, row: usize) -> &'static str {
    match (permission(card), question(card, s)) {
        (Some(p), _) if !two_way(p) => "Choose (Enter)",
        (Some(p), _) => match (row == 0, p.default_deny) {
            (true, true) => "Allow (↑ then Enter)",
            (true, false) => "Allow (Enter)",
            (false, true) => "Deny (Enter)",
            (false, false) => "Deny (↓ then Enter)",
        },
        (None, Some(q)) if q.multi_select => "Tick (Space)",
        (None, _) => "Choose (Enter)",
    }
}

#[cfg(test)]
mod tests;
