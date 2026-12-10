//! Random cards of all five sources under random keys, clicks, numbers, composer text, time, outcomes, cancels and
//! exits, driven through `RequestLock` alone, with every invariant checked after every step.

use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;

use super::*;
use crate::backend::request::{RequestBody, RequestSource, form_field};

#[derive(Clone, Debug)]
enum Op {
    Arrive(u8, u32),
    Rearrive(u8),
    Show(bool),
    Wait(u64),
    Key(CardKey, bool),
    Digit(u32),
    Click(usize),
    Submit(&'static str),
    Edit(&'static str),
    Composer(&'static str, bool),
    Settle(bool),
    SettleStray(u8, bool),
    Cancel(u8),
    Exit,
}

const TEXTS: [&str; 4] = ["", "  ", "words", "q1_other"];

fn op() -> impl Strategy<Value = Op> {
    let key = prop_oneof![
        1 => Just(CardKey::Up),
        1 => Just(CardKey::Down),
        1 => Just(CardKey::Left),
        1 => Just(CardKey::Right),
        1 => Just(CardKey::Space),
        4 => Just(CardKey::Enter),
    ];
    let text = (0..TEXTS.len()).prop_map(|i| TEXTS[i]);
    // Weighted so most runs answer several cards of every source: waits that pass the dwell, Enter, outcomes.
    prop_oneof![
        5 => any::<u8>().prop_map(Op::Rearrive),
        20 => (prop_oneof![2 => Just(0u8), 1 => Just(1), 1 => Just(2), 1 => Just(3), 3 => Just(4), 1 => Just(5), 1 => Just(6)], any::<u32>()).prop_map(|(k, seed)| Op::Arrive(k, seed)),
        10 => prop::bool::weighted(0.2).prop_map(Op::Show),
        40 => prop_oneof![0u64..120, 500u64..900].prop_map(Op::Wait),
        40 => (key, prop::bool::weighted(0.1)).prop_map(|(k, r)| Op::Key(k, r)),
        15 => (0u32..5).prop_map(Op::Digit),
        10 => (0usize..5).prop_map(Op::Click),
        12 => text.clone().prop_map(Op::Submit),
        5 => text.clone().prop_map(Op::Edit),
        25 => (text, prop::bool::weighted(0.2)).prop_map(|(t, r)| Op::Composer(t, r)),
        30 => any::<bool>().prop_map(Op::Settle),
        4 => (any::<u8>(), any::<bool>()).prop_map(|(i, ok)| Op::SettleStray(i, ok)),
        // Half the cancels hit the head, which is the card whose answer is in flight.
        10 => prop_oneof![Just(0u8), any::<u8>()].prop_map(Op::Cancel),
        1 => Just(Op::Exit),
    ]
}

/// A card of source `kind`, its shape drawn from `seed`'s bits.
fn card(id: &str, kind: u8, seed: u32) -> RequestCard {
    let bit = |i: u32| (seed >> i) & 1 == 1;
    let small = |i: u32, max: u32| (seed >> i) % (max + 1);
    let labels = ["A", "B", "C"];
    match kind {
        0 => {
            let parts: Vec<(String, usize, bool)> =
                (0..=small(0, 2)).map(|p| (format!("Q{p}"), small(4 + p * 2, 3) as usize, bit(12 + p))).collect();
            let raw = parts.iter().map(|(t, n, m)| q(t, &labels[..*n], *m)).collect();
            claude_question(id, raw, None).unwrap_or_else(|| panic!("a question card"))
        }
        1 => claude_perm(id, bit(0)),
        2 => agy_interaction(id, &labels[..1 + small(0, 2) as usize]),
        3 => agy_perm(id),
        5 => {
            let raw = (0..=small(0, 2))
                .map(|p| RawCodexQuestion {
                    id: format!("q{p}"),
                    header: None,
                    question: format!("Q{p}?"),
                    is_other: bit(12 + p),
                    is_secret: bit(20 + p),
                    options: Some(
                        labels[..small(4 + p * 2, 3) as usize]
                            .iter()
                            .map(|l| RawCodexOption { label: (*l).into(), description: None })
                            .collect(),
                    ),
                })
                .collect();
            codex_questions(id, raw, None).unwrap_or_else(|| panic!("a Codex question card"))
        }
        6 => {
            let all = [CODEX_ACCEPT, CODEX_ACCEPT_FOR_SESSION, CODEX_DECLINE, CODEX_CANCEL, "acceptWithExecpolicyAmendment"];
            let decisions = all.iter().enumerate().filter(|(i, _)| bit(*i as u32)).map(|(_, d)| (*d).to_owned()).collect();
            let raw =
                RawCodexApproval { tool: "exec_command".into(), summary: "ls".into(), input_json: "{}".into(), reason: None, decisions };
            codex_permission(id, raw, None)
        }
        _ => {
            // Up to four questions numbered sparsely from 1 to 12, so `q10` sorts lexically before `q2`.
            let mut fields = Vec::new();
            let numbers: Vec<u32> = (1..=12).filter(|i| bit(i - 1)).take(4).collect();
            for (j, i) in numbers.iter().copied().chain((numbers.is_empty()).then_some(10)).enumerate() {
                let j = j as u32;
                let n = small(12 + j * 2, 3) as usize;
                fields.push(field(&format!("q{i}"), &labels[..n], if bit(20 + j) { "array" } else { "string" }));
                if bit(24 + j) {
                    fields.push(field(&format!("q{i}_other"), &[], "string"));
                }
            }
            fields.sort_by(|a, b| a.key.cmp(&b.key));
            agy_form(id, fields).unwrap_or_else(|| panic!("a form card"))
        }
    }
}

#[derive(Default)]
struct Harness {
    lock: RequestLock,
    now: u64,
    next: u32,
    shown_at: BTreeMap<String, u64>,
    outstanding: Option<String>,
    answered_ok: BTreeSet<String>,
    ids: Vec<String>,
    made: BTreeMap<String, RequestCard>,
}

impl Harness {
    fn pending(&self) -> bool {
        self.lock.cards().next().is_some() || self.lock.in_flight().is_some()
    }

    fn head_id(&self) -> Option<String> {
        self.lock.head().map(|(c, _)| c.id.clone())
    }

    fn apply(&mut self, op: &Op) {
        let at_ms = self.now;
        let flying = self.outstanding.is_some();
        let step = match op {
            Op::Arrive(kind, seed) => {
                self.next += 1;
                let id = format!("r{}", self.next);
                self.ids.push(id.clone());
                let card = card(&id, *kind, *seed);
                self.made.insert(id, card.clone());
                self.lock.step(LockInput::Arrived(card))
            }
            Op::Rearrive(i) => {
                let Some(id) = self.ids.get(usize::from(*i) % self.ids.len().max(1)).cloned() else { return };
                let known =
                    self.answered_ok.contains(&id) || self.outstanding.as_ref() == Some(&id) || self.lock.cards().any(|(c, _)| c.id == id);
                let before = known.then(|| self.lock.clone());
                let card = self.made.get(&id).cloned().unwrap_or_else(|| panic!("{id} was made"));
                let step = self.lock.step(LockInput::Arrived(card));
                if let Some(before) = before {
                    assert_eq!(before, self.lock, "{id} arrived again and changed the lock");
                }
                step
            }
            Op::Show(typing) => {
                if let Some(id) = self.head_id() {
                    self.shown_at.insert(id, at_ms);
                }
                let box_text = if *typing { "draft" } else { "" };
                self.lock.step(LockInput::Shown { now_ms: at_ms, box_text: box_text.into() })
            }
            Op::Wait(ms) => {
                self.now += ms;
                LockStep::default()
            }
            Op::Key(key, repeat) => self.lock.step(LockInput::Key { key: *key, repeat: *repeat, at_ms }),
            Op::Digit(n) => self.lock.step(LockInput::Digit { n: *n, repeat: false, at_ms }),
            Op::Click(row) => self.lock.step(LockInput::Click { row: *row, at_ms }),
            Op::Submit(text) => self.lock.step(LockInput::Submit { text: (*text).into(), at_ms }),
            Op::Edit(text) => self.lock.step(LockInput::BoxEdited { text: (*text).into() }),
            Op::Composer(text, repeat) => {
                let pending = self.pending();
                match self.lock.composer_enter(text, *repeat, at_ms) {
                    ComposerEnter::Prompt => {
                        assert!(!pending, "a prompt left while a card pended or an answer flew");
                        LockStep::default()
                    }
                    ComposerEnter::Swallowed => {
                        assert!(pending, "Enter swallowed with nothing pending");
                        LockStep::default()
                    }
                    ComposerEnter::Card(step) => {
                        assert!(pending, "Enter went to a card that does not exist");
                        step
                    }
                }
            }
            Op::Settle(ok) => match self.outstanding.clone() {
                Some(id) => self.settle(&id, *ok),
                None => LockStep::default(),
            },
            Op::SettleStray(i, ok) => {
                let Some(id) = self.ids.get(usize::from(*i) % self.ids.len().max(1)).cloned() else { return };
                if self.outstanding.as_ref() == Some(&id) {
                    self.settle(&id, *ok)
                } else {
                    let before = self.snapshot();
                    let step = self.lock.step(LockInput::Settled { request: id, ok: *ok, error: None });
                    assert_eq!(before, self.snapshot(), "an outcome for an answer not in flight changed the lock");
                    step
                }
            }
            Op::Cancel(i) => {
                let queued: Vec<String> = self.lock.cards().map(|(c, _)| c.id.clone()).collect();
                let Some(id) = queued.get(usize::from(*i) % queued.len().max(1)).cloned() else { return };
                self.lock.step(LockInput::Cancelled { request: id })
            }
            Op::Exit => {
                self.outstanding = None;
                self.answered_ok.clear();
                self.lock.step(LockInput::HostExited)
            }
        };
        let user_input = matches!(op, Op::Key(..) | Op::Digit(_) | Op::Click(_) | Op::Submit(_) | Op::Composer(..));
        assert!(!(flying && user_input) || step.effects.is_empty(), "{op:?} emitted {:?} while an answer was in flight", step.effects);
        self.check_answers(&step, at_ms);
        self.check_state();
        // The view shows a new head as soon as it is the head; `Show` re-shows it.
        if let Some(id) = self.lock.head().filter(|(_, s)| s.shown_at.is_none()).map(|(c, _)| c.id.clone()) {
            self.shown_at.insert(id, at_ms);
            self.lock.step(LockInput::Shown { now_ms: at_ms, box_text: String::new() });
        }
    }

    fn snapshot(&self) -> Vec<(RequestCard, CardState)> {
        self.lock.cards().map(|(c, s)| (c.clone(), s.clone())).collect()
    }

    /// Settles the answer in flight; a failure re-enables exactly that card and changes no other.
    fn settle(&mut self, id: &str, ok: bool) -> LockStep {
        let before = self.snapshot();
        let step = self.lock.step(LockInput::Settled { request: id.into(), ok, error: (!ok).then(|| "failed".into()) });
        self.outstanding = None;
        if ok {
            self.answered_ok.insert(id.to_string());
            assert!(self.lock.cards().all(|(c, _)| c.id != id), "an answered card stayed");
        } else {
            let after = self.snapshot();
            let mut expected = before;
            for (c, s) in &mut expected {
                if c.id == id {
                    s.sending = false;
                }
            }
            assert_eq!(after, expected, "a failed outcome must re-enable exactly its own card");
        }
        step
    }

    fn check_answers(&mut self, step: &LockStep, at_ms: u64) {
        for (card, answer) in answers(step) {
            let shown = self.shown_at.get(&card.id).copied();
            assert!(shown.is_some_and(|t| at_ms >= t + ARRIVAL_DWELL_MS), "{} answered at {at_ms}, shown at {shown:?}", card.id);
            assert!(self.outstanding.is_none(), "an answer was sent while {:?} was in flight", self.outstanding);
            assert!(!self.answered_ok.contains(&card.id), "{} answered twice", card.id);
            self.outstanding = Some(card.id.clone());
            let wire = payload(card, answer).unwrap_or_else(|e| panic!("the card's own answer does not fit it: {e}: {answer:?}"));
            if card.source == RequestSource::AgyForm {
                check_form(card, &wire);
            }
        }
    }

    fn check_state(&self) {
        assert_eq!(self.lock.in_flight().map(str::to_string), self.outstanding, "the lock and the outcomes disagree on the flight");
        assert_eq!(self.lock.may_close_idle(), !self.pending(), "may_close_idle must mean no card and no flight");
        let sending: Vec<&str> = self.lock.cards().filter(|(_, s)| s.sending).map(|(c, _)| c.id.as_str()).collect();
        match self.lock.in_flight() {
            None => assert!(sending.is_empty(), "{sending:?} sending with nothing in flight"),
            Some(id) => assert!(sending.is_empty() || sending == [id], "{sending:?} sending while {id} is in flight"),
        }
    }
}

/// A form's answer names only its own `qN` / `qN_other` fields, in the order of its questions.
fn check_form(card: &RequestCard, wire: &AnswerPayload) {
    let RequestBody::Questions { questions } = &card.body else { panic!("a form is questions") };
    let AnswerPayload::AgyFormAccept { content } = wire else { panic!("a form's answer is an accept: {wire:?}") };
    let index = |key: &str| questions.iter().position(|q| q.key == key || q.other.as_deref() == Some(key));
    let mut last = (0, 0);
    for (key, _) in content {
        assert!(form_field(key).is_some(), "{key} is not a form field");
        let Some(at) = index(key) else { panic!("{key} is not a field of this form") };
        let number = form_field(key).map_or(0, |(n, _)| n);
        assert!((at, number) >= last, "{key} out of question order in {content:?}");
        last = (at, number);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn the_lock_keeps_its_promises(ops in prop::collection::vec(op(), 20..64)) {
        let mut h = Harness::default();
        for op in &ops {
            h.apply(op);
        }
    }
}
