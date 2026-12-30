//! A waiting card's words around the box (`answering`, `waiting_line`, `keys_line`): the button and placeholder while
//! it waits, the refusal for ⌃Enter, and the keys line under it. The card's moves and the early draft and send-failure
//! lines are `machines::request`'s; who asks is its `asker`.

use ccm_domain::backend::request::{Permission, PermissionKind, Question, RequestBody, RequestCard, RequestSource};
use ccm_domain::machines::request::{CardState, asker, no_words_line, takes_box_text};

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
    /// The CLI does nothing until the card is answered; otherwise it works on, or is idle, and the box still sends.
    pub parked: bool,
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
    let parked = parks(card);
    match (permission(card), question(card, s)) {
        (Some(_), _) if card.source.supports_deny_reason() => {
            let placeholder = format!("Or say what {} should do instead…", asker(card));
            Answering { label: "Deny".into(), placeholder, ready: typed, parked }
        }
        (Some(_), _) => Answering { label: "Answer".into(), placeholder: CHOOSE.into(), ready: false, parked },
        (None, q) => {
            let takes_text = q.is_some_and(|q| q.other.is_some());
            let ticked = q.is_some_and(|q| q.multi_select) && s.picks.get(s.part).is_some_and(|p| !p.is_empty());
            let placeholder = match (takes_text, q.is_some_and(|q| q.secret)) {
                (true, true) => SECRET_PLACEHOLDER,
                (true, false) => "Type your own answer…",
                (false, _) => CHOOSE,
            };
            Answering { label: "Answer".into(), placeholder: placeholder.into(), ready: (typed && takes_text) || ticked, parked }
        }
    }
}

/// Whether the CLI waits on the card, so Esc's stop is among its keys.
fn parks(card: &RequestCard) -> bool {
    card.source != RequestSource::CodexAsk
}

/// The placeholder of a card that takes no words: a question part of options only, or a permission whose no carries none.
const CHOOSE: &str = "Choose one of the options above";

/// Refused for ⌃Enter with text while the card waits; on a card that takes no words, why the text stays in the box.
pub fn waiting_line(card: &RequestCard, s: &CardState) -> String {
    if !takes_box_text(card, s) {
        return no_words_line(card);
    }
    let what = if permission(card).is_some() { "denies the call" } else { "answers" };
    format!("{} is waiting for your answer: Enter {what} with your text, Esc stops the reply.", asker(card))
}

/// Allow then Deny (Claude's, and Codex's command `accept` / `cancel`). One with more options is read by number.
pub fn two_way(p: &Permission) -> bool {
    matches!(p.options.iter().map(|o| o.kind).collect::<Vec<_>>().as_slice(), [PermissionKind::AllowOnce, PermissionKind::RejectOnce])
}

/// The line under the card: its keys, with `box_text` in the box, while the card has focus or not. Text in the box
/// (with the box focused) replaces the keys with what Enter does with it.
pub fn keys_line(card: &RequestCard, s: &CardState, box_text: &str, focused: bool) -> String {
    let typed = !box_text.trim().is_empty() && !focused;
    let words = takes_box_text(card, s);
    let keys = match (permission(card), question(card, s)) {
        (Some(_), _) if typed && words => return "Enter denies with your text".into(),
        (Some(_), _) if typed => return format!("{} takes no words here: empty the box to choose · {ESC}", asker(card)),
        (None, Some(_)) if typed && words => return "Enter answers with your text".into(),
        (Some(p), _) => permission_line(p, focused),
        (None, q) => question_line(q.is_some_and(|q| q.multi_select), words, focused, parks(card)),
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

fn question_line(multi: bool, takes_text: bool, focused: bool, parked: bool) -> String {
    let own = if takes_text { " · type to add your own" } else { "" };
    let keys = match (multi, focused) {
        (true, false) => format!("↑ / ↓ and Space to tick, then Enter{own} · {NUMBERS}"),
        (true, true) => format!("↑ / ↓ and Space, or a number, to tick, then Enter{own}"),
        (false, false) => format!("↑ / ↓ and Enter to choose · {NUMBERS}"),
        (false, true) => "↑ / ↓ and Enter, or a number, to choose".to_owned(),
    };
    if parked { format!("{keys} · {ESC}") } else { keys }
}

/// A permission card's heading: `Allow <tool>?`, an MCP tool as `server · tool`.
pub fn permission_title(p: &Permission) -> String {
    format!("Allow {}?", pretty_name(&p.tool))
}

/// Beside the heading when a subagent asked.
pub const SUBAGENT: &str = "Asked by a subagent";
/// After the Deny row of a two-way card whose CLI takes words with a deny.
pub const DENY_HINT: &str = " — or type below to say what to do instead";

/// The own-answer row before anything is typed for the part.
pub const OWN_ROW: &str = "Or type your own answer in the box below";

/// The box's placeholder on a part whose answer is a secret.
pub const SECRET_PLACEHOLDER: &str = "Type your answer — it stays hidden…";
/// A secret answer kept for its part, as the own-answer row shows it: its length hidden too.
pub const SECRET_MASK: &str = "••••••••";

/// The own-answer row once an answer is kept for the part.
pub fn kept_row(kept: &str) -> String {
    format!("Your answer: {kept}")
}

/// What the card shows of an answer kept for `q`: a secret's mask, else the answer.
pub fn shown_answer<'a>(q: &Question, kept: &'a str) -> &'a str {
    if q.secret { SECRET_MASK } else { kept }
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
