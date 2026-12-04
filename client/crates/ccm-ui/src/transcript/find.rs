//! In-session find's text: each searchable piece a row draws, addressed by where it draws, and searched as drawn.
//! Plain text is searched as it is; Markdown through rune-kit's rendered blocks (no `**`, no link targets), each match
//! mapped back to the source bytes the document draws (table cells' break opportunities left out of the match and kept
//! in the ranges), so a highlight lands on the very characters matched.

use std::ops::Range;

use ccm_domain::find::matcher::Matcher;
use rune_kit::markdown::Rendered;

use super::cards;
use super::tables::{BREAK, breakable};

/// What a searchable piece is in its turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    /// A prompt's text.
    User,
    /// A reply's Markdown (one document per `★ Insight` piece).
    Reply,
    /// A `∴` line's summary.
    Thinking,
    Narration,
    /// A slash or `!` command.
    Command,
    /// What a slash command printed.
    Output,
    System,
    /// A task notification's line, and its result.
    TaskSummary,
    TaskResult,
    /// A compaction's kept summary.
    Summary,
    PeerFrom,
    PeerBody,
    Card(cards::Field),
}

/// Where a piece draws: its block (`None` for the turn's own), its field, and which of the field's documents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SegId {
    pub block: Option<usize>,
    pub field: Field,
    pub doc: usize,
}

impl SegId {
    pub fn new(block: Option<usize>, field: Field) -> SegId {
        SegId { block, field, doc: 0 }
    }
}

/// One match in a piece: the bytes it covers in what the piece draws (one range in plain text, the source ranges a
/// Markdown document draws), and in Markdown the rendered block it is in with its bytes in that block's visible text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Match {
    pub ranges: Vec<Range<usize>>,
    pub shown: Option<(usize, Range<usize>)>,
}

/// One piece's text, ready to search many times.
#[derive(Clone, Debug)]
pub enum Text {
    Plain(String),
    /// Markdown as its document draws it: the source with its table cells' breaks, and each block's visible text.
    Markdown {
        src: String,
        rendered: Rendered,
        blocks: Vec<Visible>,
    },
}

/// A block's visible text without break opportunities, and where each of its bytes sits in the text with them.
#[derive(Clone, Debug)]
pub struct Visible {
    text: String,
    /// Byte `i` of `text` (and its end) at `at[i]` in the drawn text; empty when the two are the same.
    at: Vec<usize>,
}

impl Visible {
    fn new(drawn: &str) -> Visible {
        if !drawn.contains(BREAK) {
            return Visible { text: drawn.to_owned(), at: Vec::new() };
        }
        let (mut text, mut at) = (String::with_capacity(drawn.len()), Vec::with_capacity(drawn.len() + 1));
        for (i, c) in drawn.char_indices().filter(|(_, c)| *c != BREAK) {
            text.push(c);
            at.extend(i..i + c.len_utf8());
        }
        at.push(drawn.len());
        Visible { text, at }
    }

    fn drawn(&self, r: Range<usize>) -> Range<usize> {
        // A match ends after its last byte, not past a break that follows it.
        match (self.at.get(r.start), r.end.checked_sub(1).and_then(|e| self.at.get(e))) {
            (Some(&a), Some(&b)) => a..b + 1,
            _ => r,
        }
    }
}

impl Text {
    /// Markdown `src` as a document draws it.
    pub fn markdown(src: &str) -> Text {
        let src = breakable(src).into_owned();
        let rendered = Rendered::new(&src);
        let blocks = rendered.texts().map(Visible::new).collect();
        Text::Markdown { src, rendered, blocks }
    }

    /// Each match of `m` in the text a builder draws.
    pub fn find(&self, m: &Matcher) -> Vec<Match> {
        match self {
            Text::Plain(s) => {
                m.find(s).into_iter().map(|sp| Match { ranges: std::iter::once(sp.start..sp.end).collect(), shown: None }).collect()
            }
            Text::Markdown { src, rendered, blocks } => blocks
                .iter()
                .enumerate()
                .flat_map(|(b, v)| m.find(&v.text).into_iter().map(move |sp| (b, sp.start..sp.end, v.drawn(sp.start..sp.end))))
                .map(|(b, shown, drawn)| Match { ranges: rendered.source_ranges(src, b, drawn), shown: Some((b, shown)) })
                .filter(|found| !found.ranges.is_empty())
                .collect(),
        }
    }
}

impl From<cards::Drawn> for Text {
    fn from(d: cards::Drawn) -> Text {
        match d {
            cards::Drawn::Plain(s) => Text::Plain(s),
            cards::Drawn::Markdown(s) => Text::markdown(&s),
        }
    }
}
