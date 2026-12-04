//! In-session find (`⌘F`): the bar's query and toggles compiled into a span finder, matches across a transcript's
//! turns in document order, and the hand-off from a global-find result into the bar.

mod handoff;
mod transcript;

#[cfg(test)]
mod proptests;
#[cfg(test)]
mod tests;

pub use handoff::{AtTurn, active_index_after_search, seed_query, start_match_index};
pub use transcript::{FindMatch, FindScope, SegField, parse_seg_id, seg_id, transcript_matches};

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

/// The most spans one search reports; past it the rest are dropped so a pathological query cannot stall a frame.
pub const MAX_SPANS: usize = 100_000;

/// The find bar's toggles, a user preference shared across sessions and windows. All off by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FindOpts {
    /// Off: Unicode case-insensitive.
    pub case_sensitive: bool,
    /// The match must start and end at an ASCII word boundary.
    pub whole_word: bool,
    /// The query is a `regex`-crate pattern instead of literal text.
    pub regex: bool,
}

/// A match's byte range `[start, end)` in the searched text; both ends are on char boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// A compiled query, reusable across texts.
#[derive(Clone, Debug)]
pub struct Matcher {
    /// `None` for the empty query, which matches nothing.
    re: Option<Regex>,
}

impl Matcher {
    /// Compiles the bar's query. Literal mode escapes every metacharacter; an invalid pattern in regex mode is
    /// `Err` with a one-line reason for the bar to show.
    pub fn compile(query: &str, opts: FindOpts) -> Result<Matcher, String> {
        if query.is_empty() {
            return Ok(Matcher { re: None });
        }
        let pattern = if opts.regex { query.to_string() } else { escape(query) };
        // ASCII boundaries, as the find bar has always had: `é` next to a match does not make it part of a word.
        let pattern = if opts.whole_word { format!(r"(?-u:\b)(?:{pattern})(?-u:\b)") } else { pattern };
        let re = RegexBuilder::new(&pattern).case_insensitive(!opts.case_sensitive).build().map_err(|e| reason(&e))?;
        Ok(Matcher { re: Some(re) })
    }

    /// Every non-empty match in `text`, left to right and non-overlapping, at most `MAX_SPANS`.
    pub fn find(&self, text: &str) -> Vec<Span> {
        let mut out = Vec::new();
        self.find_into(text, MAX_SPANS, &mut out);
        out
    }

    /// Appends `text`'s matches to `out` until it holds `cap`.
    fn find_into(&self, text: &str, cap: usize, out: &mut Vec<Span>) {
        let Some(re) = &self.re else { return };
        // Zero-width matches (`a*`, `\b`) mark nothing on screen, so they are skipped rather than reported.
        let spans = re.find_iter(text).filter(|m| !m.is_empty()).map(|m| Span { start: m.start(), end: m.end() });
        out.extend(spans.take(cap.saturating_sub(out.len())));
    }
}

/// `term` as a pattern that matches it literally.
pub fn escape(term: &str) -> String {
    regex::escape(term)
}

/// The engine's complaint as one line: its syntax errors draw a multi-line caret diagram ending in `error: why`.
fn reason(e: &regex::Error) -> String {
    match e {
        regex::Error::Syntax(msg) => {
            let last = msg.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or(msg);
            last.trim().trim_start_matches("error: ").to_string()
        }
        regex::Error::CompiledTooBig(_) => "pattern is too large".to_string(),
        _ => e.to_string(),
    }
}
