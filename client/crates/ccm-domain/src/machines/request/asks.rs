//! Questions Codex asks without waiting (`request_user_input_async`). Its turn runs on and the user's next prompt is the
//! answer, so they never enter the host's `RequestLock`: `OpenAsks` holds those no prompt has followed, as one card.

use std::collections::BTreeMap;

use super::card::{CardState, asker};
use super::lock::{ComposerEnter, LockEffect, LockInput, LockStep, RequestLock};
use super::question::arrive;
use crate::backend::chat::{AsyncQuestion, PromptId};
use crate::backend::request::{Answer, Question, QuestionOption, RequestAnswer, RequestBody, RequestCard, RequestSource};

/// One `request_user_input_async` call, by its call id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenAsk {
    pub id: String,
    pub questions: Vec<AsyncQuestion>,
}

/// Why an ask the transcript still ends on is off the card.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Closed {
    Dismissed,
    /// By this prompt, until the transcript holds it; one that comes back to the box opens the ask again.
    Answered(PromptId),
}

/// A session's open asks and the one card that shows them, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenAsks {
    asked: Vec<OpenAsk>,
    closed: BTreeMap<String, Closed>,
    /// Holds the card alone: its dwell and single flight are every card's.
    lock: RequestLock,
}

impl OpenAsks {
    pub fn head(&self) -> Option<(&RequestCard, &CardState)> {
        self.lock.head()
    }

    /// Whether the transcript already said these are the asks no prompt has followed.
    pub fn holds(&self, asked: &[OpenAsk]) -> bool {
        self.asked == asked
    }

    /// The asks after the transcript's last prompt, newest first.
    pub fn follow(&mut self, asked: Vec<OpenAsk>) -> LockStep {
        self.asked = asked;
        self.rebuild()
    }

    /// `prompt` went to Codex: whatever it says, it answers every open ask.
    pub fn sent(&mut self, prompt: &PromptId) -> LockStep {
        for ask in &self.asked {
            self.closed.entry(ask.id.clone()).or_insert_with(|| Closed::Answered(prompt.clone()));
        }
        self.rebuild()
    }

    /// `prompt` never reached Codex: what it answered is open again.
    pub fn returned(&mut self, prompt: &PromptId) -> LockStep {
        self.closed.retain(|_, why| *why != Closed::Answered(prompt.clone()));
        self.rebuild()
    }

    /// The ask whose question is on screen.
    pub fn on_screen(&self) -> Option<&str> {
        let (questions, state) = self.shown()?;
        questions.get(state.part).and_then(|q| ask_of(&q.key))
    }

    /// The user closed `ask`; any other stays.
    pub fn dismiss(&mut self, ask: &str) -> LockStep {
        self.closed.insert(ask.to_owned(), Closed::Dismissed);
        self.rebuild()
    }

    /// Whether `ask` was closed or answered here, whatever its file says yet.
    pub fn is_closed(&self, ask: &str) -> bool {
        self.closed.contains_key(ask)
    }

    pub fn step(&mut self, input: LockInput) -> LockStep {
        self.lock.step(input)
    }

    pub fn composer_enter(&mut self, box_text: &str, repeat: bool, at_ms: u64) -> ComposerEnter {
        self.lock.composer_enter(box_text, repeat, at_ms)
    }

    /// The answer the card gave was not sent: it takes input again.
    pub fn unsent(&mut self) {
        if let Some(request) = self.lock.in_flight().map(str::to_owned) {
            self.lock.step(LockInput::Settled { request, ok: false, error: None });
        }
    }

    fn shown(&self) -> Option<(&[Question], &CardState)> {
        match self.lock.head()? {
            (RequestCard { body: RequestBody::Questions { questions }, .. }, state) => Some((questions, state)),
            _ => None,
        }
    }

    /// The card for what is open now. Each question it still asks keeps what was given for it; words typed for one that
    /// left go back to the composer, unless they left in the answer.
    fn rebuild(&mut self) -> LockStep {
        let open: Vec<&OpenAsk> = self.asked.iter().filter(|a| !self.closed.contains_key(&a.id)).collect();
        let card = codex_asks(&open);
        if card.as_ref().map(|c| &c.id) == self.lock.head().map(|(c, _)| &c.id) {
            return LockStep::default();
        }
        let was = self.shown().map(|(questions, state)| (questions.to_vec(), state.clone()));
        self.lock = RequestLock::new();
        let mut lost = Vec::new();
        let mut state = card.as_ref().map(CardState::new);
        if let Some((before, old)) = was {
            let now = card.as_ref().map(questions_of).unwrap_or_default();
            let place = |key: &str| now.iter().position(|q| q.key == key);
            for (i, q) in before.iter().enumerate() {
                match (place(&q.key), &mut state) {
                    (Some(at), Some(s)) => {
                        s.answers[at].clone_from(&old.answers[i]);
                        s.typed[at].clone_from(&old.typed[i]);
                    }
                    _ => lost.extend(old.typed[i].clone().filter(|_| !old.sending)),
                }
            }
            // A new ask is shown first; one that left leaves the reader where they were.
            let grew = now.iter().any(|q| !before.iter().any(|b| b.key == q.key));
            let part = before.get(old.part).filter(|_| !grew).and_then(|q| place(&q.key)).unwrap_or(0);
            if let Some(s) = &mut state {
                arrive(now, s, part);
            }
        }
        if let (Some(card), Some(state)) = (card, state) {
            self.lock.open(card, state);
        }
        let effects = if lost.is_empty() { Vec::new() } else { vec![LockEffect::ReturnToComposer(lost)] };
        LockStep { effects, handled: false }
    }
}

fn questions_of(card: &RequestCard) -> &[Question] {
    match &card.body {
        RequestBody::Questions { questions } => questions,
        RequestBody::Permission(_) => &[],
    }
}

/// The id of the ask the question under `key` belongs to.
fn ask_of(key: &str) -> Option<&str> {
    key.rsplit_once('/').map(|(ask, _)| ask)
}

/// Every open ask's questions as one card, each taking an option or typed words; `None` when they ask nothing.
fn codex_asks(open: &[&OpenAsk]) -> Option<RequestCard> {
    let option = |label: &String| QuestionOption { value: label.clone(), label: label.clone(), description: None, preview: None };
    let questions: Vec<Question> = open
        .iter()
        .flat_map(|ask| ask.questions.iter().enumerate().map(move |(i, q)| (format!("{}/{i}", ask.id), q)))
        .filter(|(_, q)| !q.title.trim().is_empty())
        .map(|(key, q)| Question {
            other: Some(key.clone()),
            key,
            header: None,
            text: q.title.clone(),
            options: q.options.iter().filter(|o| !o.is_empty()).map(option).collect(),
            multi_select: false,
            secret: false,
        })
        .collect();
    let id = open.iter().map(|a| a.id.as_str()).collect::<Vec<_>>().join("+");
    (!questions.is_empty()).then(|| RequestCard::new(&id, RequestSource::CodexAsk, RequestBody::Questions { questions }, None))
}

/// The prompt that gives Codex `answer`: the answer alone, or each of several under its question, quoted.
pub fn ask_prompt(card: &RequestCard, answer: &RequestAnswer) -> Option<String> {
    let RequestAnswer::Answers { answers } = answer else { return None };
    let says = |a: &Answer| a.typed.clone().unwrap_or_else(|| a.chosen.join(", "));
    if let [(_, only)] = answers.as_slice() {
        return Some(says(only));
    }
    let title = |key: &str| -> String {
        let asked = questions_of(card).iter().find(|q| q.key == key);
        asked.into_iter().flat_map(|q| q.text.lines()).map(|l| format!("> {l}\n")).collect()
    };
    let each: Vec<String> = answers.iter().map(|(key, a)| format!("{}{}", title(key), says(a))).collect();
    (!each.is_empty()).then(|| each.join("\n\n"))
}

/// Who asks and whether they are still at work, over the question.
pub fn ask_line(card: &RequestCard, running: bool) -> String {
    format!("{} asks{}", asker(card), if running { " · still working" } else { "" })
}
