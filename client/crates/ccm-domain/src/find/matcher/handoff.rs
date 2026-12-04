//! Opening the find bar from a global-find result, and where the active match lands when a search reruns.

use super::{FindMatch, FindOpts, escape};

/// A match placed by the turn it is in, which is all the hand-off rules read of it.
pub trait AtTurn {
    fn turn(&self) -> usize;
}

impl AtTurn for FindMatch {
    fn turn(&self) -> usize {
        self.turn
    }
}

/// Where the bar starts when a global-find result opens it: the first match in `turn`, else the next one after it,
/// else the last. `matches` must be in document order, as `transcript_matches` returns them.
pub fn start_match_index<M: AtTurn>(matches: &[M], turn: usize) -> usize {
    matches.iter().position(|m| m.turn() >= turn).unwrap_or(matches.len().saturating_sub(1))
}

/// The bar's query for a term global find matched literally: escaped when the saved toggles have regex on, so the
/// bar still matches it literally.
pub fn seed_query(term: &str, opts: FindOpts) -> String {
    if opts.regex { escape(term) } else { term.to_string() }
}

/// The active match once a search (re)computes. A requested start turn wins; a fresh query or toggle set starts
/// over; anything else (a live-tail append, a mode switch) keeps its place, clamped to what is left.
pub fn active_index_after_search<M: AtTurn>(prev: usize, all: &[M], fresh: bool, start_turn: Option<usize>) -> usize {
    match start_turn {
        Some(turn) => start_match_index(all, turn),
        None if fresh || all.is_empty() => 0,
        None => prev.min(all.len() - 1),
    }
}
