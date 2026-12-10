//! The secret box's promises over any run of cards, parts, typing and texts handed back.

use proptest::prelude::*;

use crate::machines::queue::return_to_box;
use crate::machines::request::{BoxSet, OnScreen, SecretBox};

#[derive(Clone, Debug)]
enum Op {
    /// The head card (`a` or `b`) at a part, secret or not; or no card.
    Show(Option<(bool, usize, bool)>),
    Type,
    GiveBack,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![prop::option::of((any::<bool>(), 0..2usize, any::<bool>())).prop_map(Op::Show), Just(Op::Type), Just(Op::GiveBack),]
}

/// The box and what was put in it, by token.
#[derive(Default)]
struct World {
    sb: SecretBox,
    text: String,
    secure: bool,
    on: Option<(String, usize, bool)>,
    /// Plain tokens: typed into a plain box, or handed back.
    plain: Vec<String>,
    secrets: Vec<String>,
    /// Typed for the secret question on screen.
    since: Vec<String>,
}

impl World {
    fn apply(&mut self, set: Option<BoxSet>) {
        if let Some(set) = set {
            (self.text, self.secure) = (set.text, set.secure);
        }
    }

    fn step(&mut self, n: usize, op: &Op) {
        let token = format!("t{n}x");
        match op {
            Op::Show(on) => {
                let on = on.map(|(a, part, secret)| (if a { "a" } else { "b" }.to_owned(), part, secret));
                if on.as_ref().map(|o| (&o.0, o.1)) != self.on.as_ref().map(|o| (&o.0, o.1)) {
                    self.since.clear();
                }
                self.on.clone_from(&on);
                let shown = on.as_ref().map(|(card, part, secret)| OnScreen { card, part: *part, secret: *secret });
                let set = self.sb.follow(shown, &self.text);
                self.apply(set);
            }
            Op::Type => {
                self.text.push_str(&format!(" {token}"));
                if self.secure {
                    self.secrets.push(token.clone())
                } else {
                    self.plain.push(token.clone())
                }
                if self.secure {
                    self.since.push(token);
                }
            }
            Op::GiveBack => {
                if !self.sb.give_back(std::slice::from_ref(&token)) {
                    self.text = return_to_box(&self.text, std::slice::from_ref(&token));
                }
                self.plain.push(token);
            }
        }
    }

    fn check(&self) {
        let secret_on = self.on.as_ref().is_some_and(|o| o.2);
        assert_eq!((self.secure, self.sb.masked()), (secret_on, secret_on), "masked exactly while a secret question shows");
        let words: Vec<&str> = self.text.split_whitespace().collect();
        if self.secure {
            assert!(words.iter().all(|w| self.since.iter().any(|s| s == w)), "a masked box holds only its question's secret: {words:?}");
        }
        let draft = self.sb.draft(&self.text);
        for s in &self.secrets {
            assert!(!draft.contains(s.as_str()), "a secret is never the stored draft");
            assert!(self.secure || !words.contains(&s.as_str()), "a plain box never shows a secret");
        }
        if self.on.is_none() {
            for p in &self.plain {
                assert!(words.contains(&p.as_str()), "{p} is lost: {:?}", self.text);
            }
        }
    }
}

proptest! {
    #[test]
    fn the_box_masks_only_its_question_s_secret_and_loses_no_plain_text(ops in prop::collection::vec(op(), 1..40)) {
        let mut w = World::default();
        for (n, op) in ops.iter().enumerate() {
            w.step(n, op);
            w.check();
        }
        w.step(ops.len(), &Op::Show(None));
        w.check();
    }
}

#[test]
fn a_plain_part_after_a_secret_keeps_the_draft_parked_until_the_card_goes() {
    let mut sb = SecretBox::default();
    let on = |part, secret| Some(OnScreen { card: "c", part, secret });
    assert_eq!(sb.follow(on(0, true), "draft"), Some(BoxSet { text: String::new(), secure: true }));
    assert_eq!(
        sb.follow(on(1, false), "hunter2"),
        Some(BoxSet { text: String::new(), secure: false }),
        "the secret wiped, the draft still parked"
    );
    assert_eq!(sb.draft("host"), "draft", "the stored draft is the parked one");
    assert!(sb.give_back(&["queued".into()]));
    assert_eq!(sb.follow(None, ""), Some(BoxSet { text: "queued\n\ndraft".into(), secure: false }));
    assert_eq!(sb.follow(None, "queued\n\ndraft"), None, "no card, nothing parked: the box is its own");
}
