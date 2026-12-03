//! A question card's moves: options chosen or ticked, own answers typed, parts answered one by one and sent together.

use crate::backend::request::{Answer, Question, RequestAnswer};

use super::card::{CardInput, CardKey, CardState, CardStep, REFUSE_TYPED};

/// Rows of a part: its options, then its own-answer row when it takes text.
fn rows(q: &Question) -> usize {
    q.options.len() + usize::from(q.other.is_some())
}

pub(super) fn step(questions: &[Question], s: &mut CardState, input: &CardInput) -> CardStep {
    let Some(q) = questions.get(s.part) else { return CardStep::handled() };
    let n = q.options.len();
    match input {
        CardInput::Click(row) => take_row(questions, s, *row),
        CardInput::Digit(d) => take_row(questions, s, (*d as usize).saturating_sub(1)),
        CardInput::Box { text } => {
            if q.other.is_none() {
                return CardStep::refused(REFUSE_TYPED);
            }
            let text = text.trim().to_string();
            let chosen = if q.multi_select { s.picks[s.part].clone() } else { Vec::new() };
            let mut step = answer_part(questions, s, chosen, Some(text));
            step.clear_box = step.answer.is_none();
            step
        }
        CardInput::Key(CardKey::Up) => {
            s.highlight = s.highlight.saturating_sub(1);
            CardStep::handled()
        }
        CardInput::Key(CardKey::Down) => {
            s.highlight = (s.highlight + 1).min(rows(q).saturating_sub(1));
            CardStep::handled()
        }
        CardInput::Key(key @ (CardKey::Left | CardKey::Right)) => {
            if questions.len() < 2 {
                return CardStep::passed();
            }
            let part = if *key == CardKey::Left { s.part.saturating_sub(1) } else { (s.part + 1).min(questions.len() - 1) };
            arrive(questions, s, part);
            CardStep::handled()
        }
        CardInput::Key(CardKey::Space) => {
            if q.multi_select && s.highlight < n {
                toggle(&mut s.picks[s.part], s.highlight);
            }
            CardStep::handled()
        }
        CardInput::Key(CardKey::Enter) => {
            let ticks = s.picks[s.part].clone();
            if q.multi_select && !ticks.is_empty() {
                let kept = s.typed[s.part].clone();
                return answer_part(questions, s, ticks, kept);
            }
            if q.multi_select && s.highlight < n {
                return answer_part(questions, s, vec![s.highlight], None);
            }
            take_row(questions, s, s.highlight)
        }
    }
}

fn toggle(ticks: &mut Vec<usize>, i: usize) {
    match ticks.binary_search(&i) {
        Ok(at) => {
            ticks.remove(at);
        }
        Err(at) => ticks.insert(at, i),
    }
}

/// Takes a row: an option chosen (or ticked, on a multi-select), or the own-answer row's kept text.
fn take_row(questions: &[Question], s: &mut CardState, row: usize) -> CardStep {
    let Some(q) = questions.get(s.part) else { return CardStep::handled() };
    if row >= q.options.len() {
        let Some(kept) = s.typed[s.part].clone().filter(|_| q.other.is_some()) else { return CardStep::handled() };
        let chosen = if q.multi_select { s.picks[s.part].clone() } else { Vec::new() };
        return answer_part(questions, s, chosen, Some(kept));
    }
    if q.multi_select {
        s.highlight = row;
        toggle(&mut s.picks[s.part], row);
        return CardStep::handled();
    }
    answer_part(questions, s, vec![row], None)
}

/// Where the highlight lands on arriving at a part: its own answer, its chosen option, or the first row.
fn arrive(questions: &[Question], s: &mut CardState, part: usize) {
    s.part = part;
    let q = &questions[part];
    let chosen = s.answers[part].as_ref().and_then(|a| a.chosen.first()).and_then(|v| q.options.iter().position(|o| &o.value == v));
    s.highlight = match (&s.typed[part], chosen) {
        (Some(_), _) if q.other.is_some() => q.options.len(),
        (_, Some(i)) if !q.multi_select => i,
        _ => 0,
    };
}

/// Records the part's answer, then moves to the next unanswered part, or past this one to review the rest, or, on the
/// last part with every part answered, sends them all.
fn answer_part(questions: &[Question], s: &mut CardState, chosen: Vec<usize>, typed: Option<String>) -> CardStep {
    let part = s.part;
    let q = &questions[part];
    let values = chosen.iter().filter_map(|&i| q.options.get(i)).map(|o| o.value.clone()).collect();
    s.answers[part] = Some(Answer { chosen: values, typed: typed.clone().filter(|t| !t.is_empty()) });
    s.typed[part] = None;
    let unanswered = (part + 1..questions.len()).chain(0..part).find(|&i| s.answers[i].is_none());
    let next = unanswered.or_else(|| (part + 1 < questions.len()).then_some(part + 1));
    let Some(next) = next else {
        let answers = questions.iter().zip(&s.answers).filter_map(|(q, a)| a.clone().map(|a| (q.key.clone(), a))).collect();
        return CardStep::answered(RequestAnswer::Answers { answers });
    };
    // The text left the composer for this part; it comes back if the card leaves unanswered.
    if let Some(t) = typed.filter(|t| !t.is_empty()) {
        s.typed[part] = Some(t);
    }
    arrive(questions, s, next);
    CardStep::handled()
}
