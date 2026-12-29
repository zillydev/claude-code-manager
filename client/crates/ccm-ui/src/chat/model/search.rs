//! The search over a list by vendor: how a query is typed, the rows it leaves and what of them it found. It matches the
//! starts of words, as `de` is inside every `opencode` id.

use std::ops::Range;

use super::ModelRow;

const BREAKS: [char; 3] = [' ', '-', '/'];
/// No vendor, name or id is as long, and a paste can be anything.
const QUERY_MAX: usize = 100;

/// `query` with `text` typed or pasted after it, on one line.
pub fn typed(query: &str, text: &str) -> String {
    let mut next = query.to_owned();
    for c in text.chars().map(|c| if c.is_whitespace() || c.is_control() { ' ' } else { c }) {
        let doubled = c == ' ' && (next.is_empty() || next.ends_with(' '));
        if !doubled && next.chars().count() < QUERY_MAX {
            next.push(c);
        }
    }
    next
}

/// How much ⌫ takes: a character, with ⌥ a word, with ⌘ everything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Erase {
    Char,
    Word,
    All,
}

pub fn erased(query: &str, erase: Erase) -> String {
    let left = match erase {
        Erase::Char => query.char_indices().next_back().map_or("", |(at, _)| &query[..at]),
        Erase::Word => {
            let words = query.trim_end_matches(BREAKS);
            words.rfind(BREAKS).map_or("", |at| &words[..=at])
        }
        Erase::All => "",
    };
    left.to_owned()
}

/// Whether every part of `query` starts a word of the row's name, vendor or id.
pub fn finds(row: &ModelRow, query: &str) -> bool {
    parts(query).all(|part| said(row).any(|text| has(text, part)) || has(&row.value, part))
}

/// Whether only its id says why `query` leaves the row in.
pub fn found_by_id(row: &ModelRow, query: &str) -> bool {
    parts(query).any(|part| !said(row).any(|text| has(text, part)))
}

/// Where `query`'s parts start words of `text`, in order and apart.
pub fn hits(text: &str, query: &str) -> Vec<Range<usize>> {
    let of = |part| word_starts(text).filter_map(move |at| Some(at..at + starts_with(&text[at..], part)?));
    let mut found: Vec<Range<usize>> = parts(query).flat_map(of).collect();
    found.sort_by_key(|hit| (hit.start, hit.end));
    found.dedup_by(|next, kept| {
        let meets = next.start <= kept.end;
        if meets {
            kept.end = kept.end.max(next.end);
        }
        meets
    });
    found
}

fn parts(query: &str) -> impl Iterator<Item = &str> {
    query.split(BREAKS).map(|part| part.trim_start_matches(|c: char| !c.is_alphanumeric())).filter(|part| !part.is_empty())
}

/// What a row says of itself without its id.
fn said(row: &ModelRow) -> impl Iterator<Item = &str> {
    std::iter::once(row.label.as_str()).chain(row.vendor.as_deref())
}

fn has(text: &str, part: &str) -> bool {
    word_starts(text).any(|at| starts_with(&text[at..], part).is_some())
}

/// Where words start: also where letters meet digits, but not after a dot, so `6` finds `GPT 6` and `V6`, never `5.6`.
fn word_starts(text: &str) -> impl Iterator<Item = usize> {
    let mut before = None;
    text.char_indices().filter_map(move |(at, c)| {
        let starts = match before.replace(c) {
            None => true,
            Some('.') => false,
            Some(was) => !was.is_alphanumeric() || was.is_alphabetic() != c.is_alphabetic(),
        };
        (c.is_alphanumeric() && starts).then_some(at)
    })
}

/// The length in `text` of `part` at its start, in either case.
fn starts_with(text: &str, part: &str) -> Option<usize> {
    let mut rest = text.char_indices();
    for want in part.chars() {
        let (_, c) = rest.next()?;
        if !c.to_lowercase().eq(want.to_lowercase()) {
            return None;
        }
    }
    Some(rest.offset())
}

#[cfg(test)]
mod tests;
