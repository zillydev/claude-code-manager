//! One card's own state and its one transition, `step_card`: where the highlight is, what each key, number, click or
//! box submit does, and the gates every input passes first (single flight, rows that exist, the arrival dwell, the
//! early draft).

use crate::backend::request::{Answer, Permission, PermissionKind, RequestAnswer, RequestBody, RequestCard, RequestSource};

use super::question;

/// After a card is shown, inputs that would send wait this long, so a keystroke meant for the composer never answers it.
pub const ARRIVAL_DWELL_MS: u64 = 500;

/// Refused for `1` on a card that starts on Deny.
pub const REFUSE_ALLOW: &str = "Choose Allow with ↑ and Enter";
/// Refused for box text on a question that takes only its options.
pub const REFUSE_TYPED: &str = "This question takes one of its options: choose one with ↑ / ↓ and Enter";

/// The keys a card takes: arrows move, Space ticks, Enter takes the highlighted row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CardKey {
    Up,
    Down,
    Left,
    Right,
    Space,
    Enter,
}

/// What reaches a card. Only `Key` other than Enter moves without sending, so only it is taken during the dwell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardInput {
    Key(CardKey),
    /// A number on the focused card: 1 names the first row.
    Digit(u32),
    /// The composer's text submitted to the card.
    Box {
        text: String,
    },
    /// A click on a row.
    Click(usize),
}

impl CardInput {
    fn sends(&self) -> bool {
        !matches!(self, CardInput::Key(k) if *k != CardKey::Enter)
    }
}

/// Where a card is. Rows: a question part's options then its own-answer row (when it takes text); a permission's options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardState {
    /// The question on screen; 0 for a permission.
    pub part: usize,
    /// The highlighted row of the part on screen.
    pub highlight: usize,
    /// Per part, the ticked option indexes of a multi-select, ascending.
    pub picks: Vec<Vec<usize>>,
    /// Per part, its answer so far.
    pub answers: Vec<Option<Answer>>,
    /// Per part, an own answer given for a part the card moved past (its text taken out of the composer).
    pub typed: Vec<Option<String>>,
    /// When the card was last shown; `None` until it is, and no sending input acts before `shown_at + ARRIVAL_DWELL_MS`.
    pub shown_at: Option<u64>,
    /// The composer held text when the card was first shown and has not been emptied since.
    pub early_draft: bool,
    /// The early-draft warning was shown: the next box submit goes through.
    pub confirming: bool,
    /// An answer is on its way; every input waits for its outcome.
    pub sending: bool,
}

impl CardState {
    /// A card not yet shown: first part, highlight on the first row (a default-deny permission's first reject).
    pub fn new(card: &RequestCard) -> Self {
        let (parts, highlight) = match &card.body {
            RequestBody::Questions { questions } => (questions.len(), 0),
            RequestBody::Permission(p) => (0, if p.default_deny { first_reject(p).unwrap_or(0) } else { 0 }),
        };
        CardState {
            part: 0,
            highlight,
            picks: vec![Vec::new(); parts],
            answers: vec![None; parts],
            typed: vec![None; parts],
            shown_at: None,
            early_draft: false,
            confirming: false,
            sending: false,
        }
    }

    /// Whether an input at `at_ms` that would send is past the arrival dwell.
    pub fn ready(&self, at_ms: u64) -> bool {
        self.shown_at.is_some_and(|shown| at_ms >= shown.saturating_add(ARRIVAL_DWELL_MS))
    }

    /// The composer's text changed: emptying it ends an early draft.
    pub fn box_edited(&mut self, text: &str) {
        if text.trim().is_empty() {
            self.early_draft = false;
            self.confirming = false;
        }
    }

    /// The own answers kept for parts moved past, which go back to the composer when the card leaves unanswered. A
    /// secret part's never does: the plain box would show it and store it as a draft.
    pub fn kept_typed(&self, card: &RequestCard) -> Vec<String> {
        let secret = |part: usize| match &card.body {
            RequestBody::Questions { questions } => questions.get(part).is_some_and(|q| q.secret),
            RequestBody::Permission(_) => false,
        };
        self.typed.iter().enumerate().filter(|(part, _)| !secret(*part)).filter_map(|(_, t)| t.clone()).collect()
    }
}

/// The part on screen takes a typed secret: the box masks what it types and keeps it out of its stored draft.
pub fn takes_secret(card: &RequestCard, s: &CardState) -> bool {
    match &card.body {
        RequestBody::Questions { questions } => questions.get(s.part).is_some_and(|q| q.secret && q.other.is_some()),
        RequestBody::Permission(_) => false,
    }
}

/// What one input did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardStep {
    /// The card's answer; the card is now sending.
    pub answer: Option<RequestAnswer>,
    /// Why the input did nothing, for the line under the composer.
    pub refusal: Option<String>,
    /// The composer's text went into the card (an own answer for a part before the last).
    pub clear_box: bool,
    /// The input was the card's, so the key's own default must not run.
    pub handled: bool,
}

impl CardStep {
    pub(super) fn handled() -> Self {
        CardStep { handled: true, ..CardStep::default() }
    }

    pub(super) fn passed() -> Self {
        CardStep::default()
    }

    pub(super) fn refused(line: &str) -> Self {
        CardStep { refusal: Some(line.to_string()), handled: true, ..CardStep::default() }
    }

    pub(super) fn answered(answer: RequestAnswer) -> Self {
        CardStep { answer: Some(answer), handled: true, ..CardStep::default() }
    }
}

/// The card's one transition. Gates, in order: an answer in flight takes nothing; a digit naming no row is ignored; a
/// sending input before the dwell ends is ignored; a blank box submit is Enter; box text where the card takes none is
/// refused and stays in the box; an early draft's first box submit is refused.
pub fn step_card(card: &RequestCard, s: &mut CardState, input: &CardInput, at_ms: u64) -> CardStep {
    if s.sending {
        return CardStep::handled();
    }
    if let CardInput::Digit(n) = input
        && !names_row(card, s, *n)
    {
        return CardStep::handled();
    }
    if input.sends() && !s.ready(at_ms) {
        return CardStep::handled();
    }
    if let CardInput::Box { text } = input {
        if text.trim().is_empty() {
            return step_card(card, s, &CardInput::Key(CardKey::Enter), at_ms);
        }
        if !takes_box_text(card, s) {
            return CardStep::refused(&no_words_line(card));
        }
        if s.early_draft && !s.confirming {
            s.confirming = true;
            return CardStep::refused(&early_draft_line(card));
        }
    }
    let step = match &card.body {
        RequestBody::Questions { questions } => question::step(questions, s, input),
        RequestBody::Permission(p) => permission(p, s, input),
    };
    if step.answer.is_some() {
        s.sending = true;
        s.confirming = false;
    }
    step
}

fn names_row(card: &RequestCard, s: &CardState, n: u32) -> bool {
    let rows = match &card.body {
        RequestBody::Questions { questions } => questions.get(s.part).map_or(0, |q| q.options.len()),
        RequestBody::Permission(p) => p.options.len(),
    };
    n >= 1 && (n as usize) <= rows
}

fn first_reject(p: &Permission) -> Option<usize> {
    p.options.iter().position(|o| matches!(o.kind, PermissionKind::RejectOnce | PermissionKind::RejectAlways))
}

fn permission(p: &Permission, s: &mut CardState, input: &CardInput) -> CardStep {
    let take = |row: usize| match p.options.get(row) {
        Some(o) => CardStep::answered(RequestAnswer::Permit { option: o.id.clone(), reason: None }),
        None => CardStep::handled(),
    };
    match input {
        CardInput::Click(row) => take(*row),
        CardInput::Digit(n) => {
            let row = (*n as usize).saturating_sub(1);
            let allows = p.options.get(row).is_some_and(|o| matches!(o.kind, PermissionKind::AllowOnce | PermissionKind::AllowAlways));
            if p.default_deny && allows { CardStep::refused(REFUSE_ALLOW) } else { take(row) }
        }
        // Words in the box (where the wire carries them) deny the call and tell the CLI what to do instead.
        CardInput::Box { text } => match first_reject(p) {
            Some(row) => {
                CardStep::answered(RequestAnswer::Permit { option: p.options[row].id.clone(), reason: Some(text.trim().to_string()) })
            }
            None => CardStep::refused("This request has no way to deny it: choose an option"),
        },
        CardInput::Key(CardKey::Up) => {
            s.highlight = s.highlight.saturating_sub(1);
            CardStep::handled()
        }
        CardInput::Key(CardKey::Down) => {
            s.highlight = (s.highlight + 1).min(p.options.len().saturating_sub(1));
            CardStep::handled()
        }
        CardInput::Key(CardKey::Left | CardKey::Right) => CardStep::passed(),
        CardInput::Key(CardKey::Space) => CardStep::handled(),
        CardInput::Key(CardKey::Enter) => take(s.highlight),
    }
}

/// The box's text answers the card: a question part's own answer, or a permission's deny words where the CLI takes
/// them (`RequestSource::supports_deny_reason`).
pub fn takes_box_text(card: &RequestCard, s: &CardState) -> bool {
    match &card.body {
        RequestBody::Questions { questions } => questions.get(s.part).is_some_and(|q| q.other.is_some()),
        RequestBody::Permission(_) => card.source.supports_deny_reason(),
    }
}

/// Refused for box text on a card that takes none; the text stays in the box.
pub fn no_words_line(card: &RequestCard) -> String {
    if is_permission(card) {
        format!(
            "{} takes no words with this answer, so your text stays in the box: empty it to choose with ↑ / ↓ and Enter, or Shift+Tab to the card for numbers",
            asker(card)
        )
    } else {
        REFUSE_TYPED.into()
    }
}

/// Who asks, as the card's lines name it.
pub fn asker(card: &RequestCard) -> &'static str {
    let provider = match card.source {
        RequestSource::ClaudeQuestion | RequestSource::ClaudePermission => crate::Provider::Claude,
        RequestSource::AgyInteraction | RequestSource::AgyPermission | RequestSource::AgyForm => crate::Provider::Agy,
        RequestSource::CodexApproval | RequestSource::CodexQuestion | RequestSource::CodexAsk => crate::Provider::Codex,
        RequestSource::OpenCodePermission | RequestSource::OpenCodeForm => crate::Provider::OpenCode,
    };
    provider.who()
}

fn is_permission(card: &RequestCard) -> bool {
    matches!(card.body, RequestBody::Permission(_))
}

/// Refused for the first box submit of an early draft.
pub fn early_draft_line(card: &RequestCard) -> String {
    let who = asker(card);
    if is_permission(card) {
        format!(
            "{who} asked for permission while you were typing. Enter again denies the call with your text, or Shift+Tab to choose on the card and keep it."
        )
    } else {
        format!("{who} asked while you were typing. Enter again answers with your text, or Shift+Tab to choose on the card and keep it.")
    }
}

/// Said when an answer did not reach `who` (the card's `asker`); the card takes input again and the composer keeps its text.
pub fn send_failure_line(who: &str, error: Option<&str>) -> String {
    match error {
        Some(e) if e.to_ascii_lowercase().contains("not waiting on request") => {
            format!("Your answer wasn't sent: {who} is no longer waiting for it. It's still in the box.")
        }
        _ => "Your answer wasn't sent. It's still in the box.".into(),
    }
}
