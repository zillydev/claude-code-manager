//! What the reader opened, closed or lifted against the mode's defaults: a ∴ line, a tool call's parts, a task's or
//! peer message's body, a clamped body's "show all". Keyed by the turn's row key, the block and the part, so a delta
//! that grows the turn keeps them; a mode switch drops them all, so each mode opens on its own defaults.

use std::collections::{BTreeMap, BTreeSet};

/// Which part of a turn a fold names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Part {
    /// A `∴` line's whole text.
    Thinking,
    /// A tool call's input, output and file changes.
    Input,
    Output,
    Changes,
    /// A turn-level body: a task notification's result, a peer message's text, `!` or command output, a compaction
    /// summary.
    Body,
}

/// One foldable part: the turn's row key, the block it sits in (`None` for a turn-level body) and the part.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FoldKey {
    pub turn: String,
    pub block: Option<usize>,
    pub part: Part,
}

impl FoldKey {
    pub fn new(turn: &str, block: Option<usize>, part: Part) -> FoldKey {
        FoldKey { turn: turn.to_owned(), block, part }
    }

    /// The key of the frame around the box this part's body scrolls in, unique in its row: find centres the frame in
    /// the transcript, since a centring request moves only the viewport nearest its target.
    pub fn frame(&self) -> String {
        match self.block {
            Some(at) => format!("frame-{at}-{:?}", self.part),
            None => format!("frame-{:?}", self.part),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Folds {
    /// Parts the reader opened (`true`) or closed (`false`) against the mode.
    open: BTreeMap<FoldKey, bool>,
    /// Clamped bodies the reader lifted to their whole text.
    lifted: BTreeSet<FoldKey>,
    /// Parts find holds open while its active match is in them.
    revealed: BTreeSet<FoldKey>,
    /// Revealed bodies the reader clamped again, until find stops holding them.
    lowered: BTreeSet<FoldKey>,
}

#[derive(Clone, Debug)]
pub(super) struct CallFold {
    part: Part,
    open: Option<bool>,
    lifted: bool,
}

impl Folds {
    pub(super) fn take_call(&mut self, row: &str, block: usize) -> Vec<CallFold> {
        [Part::Input, Part::Output, Part::Changes]
            .into_iter()
            .filter_map(|part| {
                let key = FoldKey::new(row, Some(block), part);
                let open = self.open.remove(&key);
                let lifted = self.lifted.remove(&key);
                (open.is_some() || lifted).then_some(CallFold { part, open, lifted })
            })
            .collect()
    }

    pub(super) fn put_call(&mut self, row: &str, block: usize, choices: Vec<CallFold>) {
        for choice in choices {
            let key = FoldKey::new(row, Some(block), choice.part);
            if let Some(open) = choice.open {
                self.open.insert(key.clone(), open);
            }
            if choice.lifted {
                self.lifted.insert(key);
            }
        }
    }

    /// Whether `key` draws open: find's reveal first, then the reader's choice, then the mode's `default`.
    pub fn is_open(&self, key: &FoldKey, default: bool) -> bool {
        self.revealed.contains(key) || self.open.get(key).copied().unwrap_or(default)
    }

    pub fn is_lifted(&self, key: &FoldKey) -> bool {
        !self.lowered.contains(key) && (self.lifted.contains(key) || self.revealed.contains(key))
    }

    /// The reader opened or closed `key`; it stops being find's to hold open.
    pub fn set(&mut self, key: FoldKey, open: bool) {
        self.revealed.remove(&key);
        self.open.insert(key, open);
    }

    /// The reader's `show all` or `show less`. On a body find holds lifted, `show less` clamps it until find lets go.
    pub fn toggle_lift(&mut self, key: FoldKey) {
        if self.revealed.contains(&key) {
            self.lifted.remove(&key);
            if !self.lowered.remove(&key) {
                self.lowered.insert(key);
            }
        } else if !self.lifted.remove(&key) {
            self.lifted.insert(key);
        }
    }

    /// Whether find holds `key` open.
    pub fn is_revealed(&self, key: &FoldKey) -> bool {
        self.revealed.contains(key)
    }

    /// The parts find holds open; true when that changed what draws.
    pub fn reveal(&mut self, keys: BTreeSet<FoldKey>) -> bool {
        let changed = keys != self.revealed;
        self.lowered.retain(|k| keys.contains(k));
        self.revealed = keys;
        changed
    }

    /// Turn `from` is drawn as `to` from now on (a live reply taking its file uuid): the reader's choices move with it,
    /// never over one already made under `to`. Find's reveal is its own to recompute.
    pub fn rename(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        let moved = |k: &FoldKey| FoldKey { turn: to.to_owned(), ..k.clone() };
        let taken: Vec<(FoldKey, bool)> = self.open.extract_if(.., |k, _| k.turn == from).collect();
        for (k, open) in taken {
            self.open.entry(moved(&k)).or_insert(open);
        }
        let lifted: Vec<FoldKey> = self.lifted.extract_if(.., |k| k.turn == from).collect();
        let lowered: Vec<FoldKey> = self.lowered.extract_if(.., |k| k.turn == from).collect();
        for (k, lift) in lifted.iter().map(|k| (k, true)).chain(lowered.iter().map(|k| (k, false))) {
            let k = moved(k);
            if !self.lifted.contains(&k) && !self.lowered.contains(&k) {
                if lift { &mut self.lifted } else { &mut self.lowered }.insert(k);
            }
        }
    }

    /// A mode switch: every choice the reader made goes.
    pub fn reset(&mut self) {
        self.open.clear();
        self.lifted.clear();
        self.lowered.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renamed_turn_keeps_its_choices_and_never_overrides_the_new_names() {
        let mut folds = Folds::default();
        let (input, thinking) = (FoldKey::new("live:m1", Some(1), Part::Input), FoldKey::new("live:m1", Some(0), Part::Thinking));
        folds.set(input.clone(), true);
        folds.set(thinking.clone(), true);
        folds.toggle_lift(input.clone());
        folds.set(FoldKey::new("a1", Some(0), Part::Thinking), false);
        folds.rename("live:m1", "a1");
        let (to_input, to_thinking) = (FoldKey::new("a1", Some(1), Part::Input), FoldKey::new("a1", Some(0), Part::Thinking));
        assert!(folds.is_open(&to_input, false) && folds.is_lifted(&to_input), "the choice and the lift move");
        assert!(!folds.is_open(&input, false) && !folds.is_lifted(&input), "nothing stays under the old name");
        assert!(!folds.is_open(&to_thinking, true), "a choice already made under the new name stands");
        assert!(!folds.is_open(&thinking, false));
    }

    #[test]
    fn a_renamed_clamp_never_overrides_a_lift_already_made_under_the_new_name() {
        let (mut folds, from, to) = (Folds::default(), FoldKey::new("m", Some(0), Part::Output), FoldKey::new("a", Some(0), Part::Output));
        folds.reveal(BTreeSet::from([from.clone()]));
        folds.toggle_lift(from.clone());
        folds.toggle_lift(to.clone());
        folds.rename("m", "a");
        assert!(folds.is_lifted(&to), "the show all under the new name stands");
        folds.toggle_lift(to.clone());
        assert!(!folds.is_lifted(&to), "one show less clamps it, with no stale clamp beside the lift");
    }

    #[test]
    fn show_less_on_a_body_find_lifted_clamps_it_until_find_lets_go() {
        let (mut folds, k) = (Folds::default(), FoldKey::new("t", Some(0), Part::Output));
        folds.reveal(BTreeSet::from([k.clone()]));
        assert!(folds.is_lifted(&k));
        folds.toggle_lift(k.clone());
        assert!(!folds.is_lifted(&k), "show less clamps the body find lifted");
        folds.reveal(BTreeSet::new());
        assert!(!folds.is_lifted(&k), "the body stays clamped once find moves off");
        folds.reveal(BTreeSet::from([k.clone()]));
        assert!(folds.is_lifted(&k), "find coming back lifts it again");
        folds.toggle_lift(k.clone());
        folds.toggle_lift(k.clone());
        assert!(folds.is_lifted(&k), "show all lifts it again while find holds it");
        folds.reveal(BTreeSet::new());
        folds.toggle_lift(k.clone());
        assert!(folds.is_lifted(&k), "the reader's own show all, find aside");
    }
}
