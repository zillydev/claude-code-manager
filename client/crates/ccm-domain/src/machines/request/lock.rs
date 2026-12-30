//! A session's request lock: the FIFO of cards its CLI is parked on (the head is the one shown), the one answer in
//! flight, and the composer's Enter while either exists. The host manager owns one per hosted session.

use std::collections::{BTreeSet, VecDeque};

use crate::backend::request::{RequestAnswer, RequestCard};

/// Why the host refuses an answer while another is in flight.
pub const ANSWER_IN_FLIGHT: &str = "An answer is already on its way.";
/// Why the host refuses an answer to a card it does not hold.
pub const ANSWER_UNKNOWN: &str = "That question was already answered or withdrawn.";

use super::card::{CardInput, CardKey, CardState, asker, send_failure_line, step_card};

/// What reaches the lock: the CLI's cards and their outcomes, the view's showing, and the user's input on the head card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockInput {
    /// `ChatEvent::Request`. A card whose id is queued, in flight or already answered is ignored.
    Arrived(RequestCard),
    /// The view drew the head card (it arrived, its session was opened, the window came back): the dwell restarts.
    /// `box_text` is the composer's text; held at the first showing it makes an early draft.
    Shown {
        now_ms: u64,
        box_text: String,
    },
    /// A key on the focused card; `repeat` is a held key's auto-repeat.
    Key {
        key: CardKey,
        repeat: bool,
        at_ms: u64,
    },
    /// A number on the focused card (1 is the first row); `repeat` is a held key's auto-repeat.
    Digit {
        n: u32,
        repeat: bool,
        at_ms: u64,
    },
    Click {
        row: usize,
        at_ms: u64,
    },
    /// The composer's text submitted to the card (its Answer or Deny button).
    Submit {
        text: String,
        at_ms: u64,
    },
    /// The composer's text changed.
    BoxEdited {
        text: String,
    },
    /// `ChatEvent::RequestSettled`: the answer in flight reached the CLI, or failed.
    Settled {
        request: String,
        ok: bool,
        error: Option<String>,
    },
    /// `ChatEvent::RequestCancelled`: the CLI withdrew the card.
    Cancelled {
        request: String,
    },
    /// The CLI exited: every card goes, unanswered, and the next host's ids start fresh.
    HostExited,
    /// An answer a window's own lock already decided (`ChatCommand::Answer`), at the host: it goes out when `request`
    /// pends and no answer is in flight, and is refused otherwise.
    Answer {
        request: String,
        answer: RequestAnswer,
    },
}

/// What the host manager and the view must do after a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockEffect {
    /// Write this answer (`DriverInput::Answer`). Exactly one `Settled` for its id must follow.
    Answer { card: Box<RequestCard>, answer: RequestAnswer },
    /// A line under the composer saying why an input did nothing.
    Refuse(String),
    /// The composer's text went into the card: empty the composer.
    ClearBox,
    /// The answer that carried the composer's text went through: empty the composer if it still holds this text.
    ClearBoxIf(String),
    /// Own answers of a card that left unanswered, back to the composer oldest first.
    ReturnToComposer(Vec<String>),
}

/// What one input did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LockStep {
    pub effects: Vec<LockEffect>,
    /// The input was the lock's: the key's own default must not run.
    pub handled: bool,
}

/// What the composer's Enter (or any key that would send a prompt) does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ComposerEnter {
    /// No card pends and no answer is in flight: send the prompt.
    Prompt,
    /// Taken by nothing: a held repeat, or an answer in flight.
    Swallowed,
    /// Went to the head card.
    Card(LockStep),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    card: RequestCard,
    state: CardState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Flight {
    id: String,
    /// The composer text the answer carried.
    sent: Option<String>,
    /// The card was cancelled meanwhile: its own answers, returned to the composer unless the answer went through.
    gone: Option<Vec<String>>,
    /// Who asked, for the line when the answer does not go through.
    asker: &'static str,
}

/// One session's cards and its answer in flight.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RequestLock {
    queue: VecDeque<Entry>,
    flight: Option<Flight>,
    /// Ids whose answer went through in this host: never answered again.
    answered: BTreeSet<String>,
}

impl RequestLock {
    /// A lock with no card and nothing in flight.
    pub fn new() -> Self {
        Self::default()
    }

    /// The card shown, with its state.
    pub fn head(&self) -> Option<(&RequestCard, &CardState)> {
        self.queue.front().map(|e| (&e.card, &e.state))
    }

    /// Puts `card` last with the state it already had elsewhere.
    pub(super) fn open(&mut self, card: RequestCard, state: CardState) {
        self.queue.push_back(Entry { card, state });
    }

    /// Every pending card, head first.
    pub fn cards(&self) -> impl Iterator<Item = (&RequestCard, &CardState)> {
        self.queue.iter().map(|e| (&e.card, &e.state))
    }

    /// The id whose answer is on its way.
    pub fn in_flight(&self) -> Option<&str> {
        self.flight.as_ref().map(|f| f.id.as_str())
    }

    /// Close-idle may end the host: no card pends and no answer is in flight.
    pub fn may_close_idle(&self) -> bool {
        self.queue.is_empty() && self.flight.is_none()
    }

    /// The lock's one transition.
    pub fn step(&mut self, input: LockInput) -> LockStep {
        match input {
            LockInput::Arrived(card) => {
                let known = self.answered.contains(&card.id)
                    || self.in_flight() == Some(card.id.as_str())
                    || self.queue.iter().any(|e| e.card.id == card.id);
                if !known {
                    self.queue.push_back(Entry { state: CardState::new(&card), card });
                }
                LockStep::default()
            }
            LockInput::Shown { now_ms, box_text } => {
                if let Some(head) = self.queue.front_mut() {
                    if head.state.shown_at.is_none() {
                        head.state.early_draft = !box_text.trim().is_empty();
                    }
                    head.state.shown_at = Some(now_ms);
                }
                LockStep::default()
            }
            // A held Enter or number would answer part after part.
            LockInput::Key { key: CardKey::Enter, repeat: true, .. } | LockInput::Digit { repeat: true, .. } => {
                LockStep { effects: Vec::new(), handled: self.head().is_some() }
            }
            LockInput::Key { key, at_ms, .. } => self.card_input(CardInput::Key(key), at_ms),
            LockInput::Digit { n, at_ms, .. } => self.card_input(CardInput::Digit(n), at_ms),
            LockInput::Click { row, at_ms } => self.card_input(CardInput::Click(row), at_ms),
            LockInput::Submit { text, at_ms } => self.card_input(CardInput::Box { text }, at_ms),
            LockInput::BoxEdited { text } => {
                if let Some(head) = self.queue.front_mut() {
                    head.state.box_edited(&text);
                }
                LockStep::default()
            }
            LockInput::Settled { request, ok, error } => self.settle(&request, ok, error.as_deref()),
            LockInput::Answer { request, answer } => self.answer(&request, answer),
            LockInput::Cancelled { request } => self.cancel(&request),
            LockInput::HostExited => {
                // Ids are unique only within one process: Agy's JSON-RPC ids start over in the next host.
                self.answered.clear();
                let mut texts: Vec<String> = self.flight.take().and_then(|f| f.gone).unwrap_or_default();
                texts.extend(self.queue.drain(..).flat_map(|e| e.state.kept_typed(&e.card)));
                LockStep { effects: returned(texts), handled: false }
            }
        }
    }

    /// The composer's Enter: never a prompt while a card pends or an answer is in flight, so a double Enter never leaks.
    pub fn composer_enter(&mut self, box_text: &str, repeat: bool, at_ms: u64) -> ComposerEnter {
        if self.may_close_idle() {
            return ComposerEnter::Prompt;
        }
        if repeat || self.flight.is_some() {
            return ComposerEnter::Swallowed;
        }
        let input = if box_text.trim().is_empty() { CardInput::Key(CardKey::Enter) } else { CardInput::Box { text: box_text.to_string() } };
        ComposerEnter::Card(self.card_input(input, at_ms))
    }

    fn card_input(&mut self, input: CardInput, at_ms: u64) -> LockStep {
        let Some(head) = self.queue.front_mut() else { return LockStep::default() };
        if self.flight.is_some() {
            return LockStep { effects: Vec::new(), handled: true };
        }
        let step = step_card(&head.card, &mut head.state, &input, at_ms);
        let mut effects = Vec::new();
        if let Some(line) = step.refusal {
            effects.push(LockEffect::Refuse(line));
        }
        if step.clear_box {
            effects.push(LockEffect::ClearBox);
        }
        if let Some(answer) = step.answer {
            let sent = match input {
                CardInput::Box { text } if !text.trim().is_empty() => Some(text),
                _ => None,
            };
            self.flight = Some(Flight { id: head.card.id.clone(), sent, gone: None, asker: asker(&head.card) });
            effects.push(LockEffect::Answer { card: Box::new(head.card.clone()), answer });
        }
        LockStep { effects, handled: step.handled }
    }

    fn answer(&mut self, request: &str, answer: RequestAnswer) -> LockStep {
        let refuse = |why: &str| LockStep { effects: vec![LockEffect::Refuse(why.to_string())], handled: true };
        if self.flight.is_some() {
            return refuse(ANSWER_IN_FLIGHT);
        }
        let Some(entry) = self.queue.iter_mut().find(|e| e.card.id == request) else { return refuse(ANSWER_UNKNOWN) };
        entry.state.sending = true;
        self.flight = Some(Flight { id: request.to_string(), sent: None, gone: None, asker: asker(&entry.card) });
        LockStep { effects: vec![LockEffect::Answer { card: Box::new(entry.card.clone()), answer }], handled: true }
    }

    fn settle(&mut self, request: &str, ok: bool, error: Option<&str>) -> LockStep {
        if self.in_flight() != Some(request) {
            return LockStep::default();
        }
        let Some(flight) = self.flight.take() else { return LockStep::default() };
        let at = self.queue.iter().position(|e| e.card.id == request);
        let mut effects = Vec::new();
        if ok {
            self.answered.insert(flight.id);
            if let Some(at) = at {
                self.queue.remove(at);
            }
            effects.extend(flight.sent.map(LockEffect::ClearBoxIf));
        } else if let Some(entry) = at.and_then(|at| self.queue.get_mut(at)) {
            entry.state.sending = false;
            effects.push(LockEffect::Refuse(send_failure_line(flight.asker, error)));
        } else {
            effects.push(LockEffect::Refuse(send_failure_line(flight.asker, error)));
            effects.extend(returned(flight.gone.unwrap_or_default()));
        }
        LockStep { effects, handled: false }
    }

    fn cancel(&mut self, request: &str) -> LockStep {
        let Some(at) = self.queue.iter().position(|e| e.card.id == request) else { return LockStep::default() };
        let Some(entry) = self.queue.remove(at) else { return LockStep::default() };
        let typed = entry.state.kept_typed(&entry.card);
        match self.flight.as_mut() {
            // Whether it was answered waits for the answer's outcome.
            Some(flight) if flight.id == request => {
                flight.gone = Some(typed);
                LockStep::default()
            }
            _ => LockStep { effects: returned(typed), handled: false },
        }
    }
}

fn returned(texts: Vec<String>) -> Vec<LockEffect> {
    if texts.is_empty() { Vec::new() } else { vec![LockEffect::ReturnToComposer(texts)] }
}
