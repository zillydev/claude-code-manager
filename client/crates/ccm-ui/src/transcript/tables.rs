//! Tables in a Markdown document: where a long token in a cell may break, so its column narrows as Tauri's
//! `word-break: break-word` lets it, and where each top-level block's source lies, so a table wider than the column
//! can scroll on its own under a bar, and a block's image thumbnails can draw under it, while the blocks around keep
//! their spacing.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use ccm_domain::backend::transcript::{Block, Turn, TurnKind};
use pulldown_cmark::{Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};

/// A zero-width space: a break opportunity that draws nothing. The transcript's copy strips it.
pub const BREAK: char = '\u{200b}';
/// A token this many characters long gets break opportunities; a shorter one keeps its width.
const LONG: usize = 20;
/// The most characters a long token runs between two of its break opportunities.
const RUN: usize = 12;

/// rune-kit's parser options, so blocks split where its renderer sees them.
fn options() -> Options {
    Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS
}

/// Whether any text `turn` draws holds a `|`: only then can its Markdown hold a table, the one thing in a row that lays
/// out to the reading column's width.
pub fn in_turn(turn: &Turn) -> bool {
    let any = |texts: &[Option<&str>]| texts.iter().flatten().any(|t| t.contains('|'));
    match &turn.kind {
        TurnKind::User { text, images: _ } | TurnKind::System { text } | TurnKind::ApiError { text } => text.contains('|'),
        TurnKind::Assistant { model: _, effort: _, blocks } => blocks.iter().any(|b| match b {
            Block::Text { text } | Block::Thinking { text, summarized: _ } | Block::Narration { text } => text.contains('|'),
            Block::ToolCall { id: _, name: _, input_json, summary, result } => {
                any(&[Some(input_json.as_str()), Some(summary.as_str()), result.as_ref().map(|r| r.text.as_str())])
            }
        }),
        TurnKind::Command { command, output } => any(&[Some(command.as_str()), output.as_deref()]),
        TurnKind::Bash { command, output, stderr } => any(&[Some(command.as_str()), output.as_deref(), stderr.as_deref()]),
        TurnKind::TaskNotification { text, status: _, summary } => any(&[Some(text.as_str()), summary.as_deref()]),
        TurnKind::PeerMessage { kind: _, from: _, color: _, tag: _, text } => text.contains('|'),
        TurnKind::Compaction { messages_before: _, summary } => any(&[summary.as_deref()]),
        TurnKind::Interrupted => false,
    }
}

/// `src` with a [`BREAK`] in every long token of a table cell: after each `/` (and `_ . - :` in code), and every
/// [`RUN`] letters or digits otherwise. A token that may be a link (`://`, `www.`, `@`) stays whole, so its link does.
pub fn breakable(src: &str) -> Cow<'_, str> {
    if !src.contains('|') {
        return Cow::Borrowed(src);
    }
    let mut at = Vec::new();
    let (mut cells, mut links): (usize, Vec<bool>) = (0, Vec::new());
    for (event, range) in Parser::new_ext(src, options()).into_offset_iter() {
        match event {
            Event::Start(Tag::TableCell) => cells += 1,
            Event::End(TagEnd::TableCell) => cells = cells.saturating_sub(1),
            Event::Start(Tag::Link { link_type, .. }) => links.push(matches!(link_type, LinkType::Autolink | LinkType::Email)),
            Event::End(TagEnd::Link) => {
                links.pop();
            }
            Event::Text(_) | Event::Code(_) if cells > 0 && !links.contains(&true) => {
                let code = matches!(event, Event::Code(_));
                breaks(&src[range.clone()], range.start, code, &mut at);
            }
            _ => {}
        }
    }
    if at.is_empty() {
        return Cow::Borrowed(src);
    }
    at.sort_unstable();
    at.dedup();
    let mut out = String::with_capacity(src.len() + at.len() * BREAK.len_utf8());
    let mut from = 0;
    for i in at {
        out.push_str(&src[from..i]);
        out.push(BREAK);
        from = i;
    }
    out.push_str(&src[from..]);
    Cow::Owned(out)
}

/// The byte offsets, `base` on, where `piece`'s long tokens take a break.
fn breaks(piece: &str, base: usize, code: bool, at: &mut Vec<usize>) {
    let mut start = None;
    for (i, c) in piece.char_indices().chain(std::iter::once((piece.len(), ' '))) {
        match (c.is_whitespace(), start) {
            (true, Some(s)) => {
                token(&piece[s..i], base + s, code, at);
                start = None;
            }
            (false, None) => start = Some(i),
            _ => {}
        }
    }
}

fn token(token: &str, base: usize, code: bool, at: &mut Vec<usize>) {
    let linky = token.contains("://") || token.contains("www.") || token.contains('@');
    if token.chars().count() < LONG || (linky && !code) {
        return;
    }
    let after = |p: char| p == '/' || (code && "_.-:".contains(p));
    let (mut since, mut prev) = (0, None);
    for (i, c) in token.char_indices() {
        match prev {
            Some(p) if c.is_ascii_alphanumeric() && (after(p) || (since >= RUN && p.is_ascii_alphanumeric())) => {
                at.push(base + i);
                since = 1;
            }
            _ => since += 1,
        }
        prev = Some(c);
    }
}

/// What a top-level block is, for the margins between two of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Para,
    Heading(u8),
    List,
    Quote,
    Code,
    Rule,
    Table,
}

/// A run of top-level blocks: one table, or the blocks between tables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part<'a> {
    pub src: &'a str,
    /// Where `src` starts in the document's source.
    pub at: usize,
    pub table: bool,
    pub first: Kind,
    pub last: Kind,
}

/// `src`'s top-level blocks in runs, each table a run of its own, and a run ending after each block that holds one of
/// the byte offsets `ends`. A link reference definition is no block: a run leaves out those between blocks, so a run
/// drawn alone carries `defs`.
pub fn parts<'a>(src: &'a str, ends: &[usize]) -> Vec<Part<'a>> {
    let mut blocks: Vec<(Kind, Range<usize>)> = Vec::new();
    let mut depth: usize = 0;
    for (event, range) in Parser::new_ext(src, options()).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0 {
                    blocks.push((kind(&tag), range));
                }
                depth += 1;
            }
            Event::End(_) => depth = depth.saturating_sub(1),
            Event::Rule if depth == 0 => blocks.push((Kind::Rule, range)),
            _ => {}
        }
    }
    let mut out: Vec<Part<'a>> = Vec::new();
    let mut run: Option<(Kind, Kind, Range<usize>)> = None;
    let flush = |run: &mut Option<(Kind, Kind, Range<usize>)>, out: &mut Vec<Part<'a>>| {
        if let Some((first, last, r)) = run.take() {
            out.push(Part { at: r.start, src: &src[r], table: false, first, last });
        }
    };
    for (k, r) in blocks {
        if k == Kind::Table {
            flush(&mut run, &mut out);
            out.push(Part { at: r.start, src: &src[r], table: true, first: k, last: k });
            continue;
        }
        let cut = ends.iter().any(|at| r.contains(at));
        run = Some(match run.take() {
            Some((first, _, prior)) => (first, k, prior.start..r.end),
            None => (k, k, r),
        });
        if cut {
            flush(&mut run, &mut out);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// `src`'s link reference definitions as written, one a line in source order (empty without any): what a run split out
/// of it appends so its reference links still resolve.
pub fn defs(src: &str) -> String {
    if !src.contains("]:") {
        return String::new();
    }
    let parser = Parser::new_ext(src, options());
    let mut spans: Vec<Range<usize>> = parser.reference_definitions().iter().map(|(_, def)| def.span.clone()).collect();
    spans.sort_by_key(|span| span.start);
    spans.into_iter().filter_map(|span| src.get(span)).map(str::trim).collect::<Vec<_>>().join("\n")
}

fn kind(tag: &Tag) -> Kind {
    match tag {
        Tag::Heading { level, .. } => Kind::Heading(heading(*level)),
        Tag::List(_) | Tag::Item => Kind::List,
        Tag::BlockQuote(_) => Kind::Quote,
        Tag::CodeBlock(_) => Kind::Code,
        Tag::Table(_) => Kind::Table,
        _ => Kind::Para,
    }
}

fn heading(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        _ => 4,
    }
}

/// A source holding a table as its document draws it: with its cells' break opportunities, in runs around its
/// top-level tables, each table's narrowest width read once. None of it depends on the reading column's width.
#[derive(Debug)]
pub struct Laid {
    pub src: String,
    pub runs: Vec<Run>,
    /// Its link reference definitions (`defs`), which each run drawn alone carries.
    pub defs: String,
}

#[derive(Debug)]
pub struct Run {
    /// Its bytes of `Laid::src`.
    pub range: Range<usize>,
    pub first: Kind,
    pub last: Kind,
    /// A table's narrowest width; `None` for a run of other blocks.
    pub table_w: Option<f32>,
}

/// Each source laid so far under one look (the widths are its fonts'), kept for the transcript's life so a width
/// change only compares widths; rune-kit keeps its own parse of each source.
#[derive(Debug, Default)]
pub struct Tables {
    look: Cell<u64>,
    laid: RefCell<HashMap<String, Rc<Laid>>>,
    /// How many sources were laid.
    count: Cell<u64>,
}

impl Tables {
    /// `src` laid under look `look`, `table_w` giving a table's narrowest width from its source; read again only for a
    /// new source or look.
    pub fn laid(&self, src: &str, look: u64, table_w: impl Fn(&str) -> Option<f32>) -> Rc<Laid> {
        if self.look.replace(look) != look {
            self.laid.borrow_mut().clear();
        }
        if let Some(laid) = self.laid.borrow().get(src) {
            return Rc::clone(laid);
        }
        self.count.set(self.count.get() + 1);
        let broken = breakable(src).into_owned();
        let runs = parts(&broken, &[])
            .into_iter()
            .map(|p| Run {
                range: p.at..p.at + p.src.len(),
                first: p.first,
                last: p.last,
                table_w: if p.table { table_w(p.src) } else { None },
            })
            .collect();
        let defs = defs(&broken);
        let laid = Rc::new(Laid { src: broken, runs, defs });
        self.laid.borrow_mut().insert(src.to_owned(), Rc::clone(&laid));
        laid
    }

    pub fn count(&self) -> u64 {
        self.count.get()
    }
}
