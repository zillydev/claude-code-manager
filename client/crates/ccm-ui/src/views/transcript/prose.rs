//! Markdown in a turn: a reply's text with its `★ Insight` callouts drawn apart (`MarkdownBlock.tsx`), inline code that
//! names a file drawn as a link, and links routed through the window. Every Markdown leaves its own selection group,
//! so one drag crosses rows (rune-kit's `selectable` makes each document a group of its own). Code wraps; a table
//! fills its width, its cells' long paths break, and a top-level table whose narrowest columns are still wider than
//! the column is split out to scroll sideways above a bar shown at rest, the blocks around it spaced as before.

use rune::{El, Span, TextStyle, Tx, col, el, rich, row, text};
use rune_kit::markdown::{Block, Inline, Style, parse};
use rune_kit::{Markdown, MarkdownStyle, ScrollBar};

use super::body::rule;
use super::ctx::RowCtx;
use super::marks;
use super::shots::{hook, inline_thumbs};
use crate::state::State;
use crate::state::transcript::{Found, Shots};
use crate::tokens::bars;
use crate::tokens::markdown::{Doc, Margins, inline_code_pad, inline_span, table_min_w};
use crate::tokens::size;
use crate::tokens::transcript::QUOTE_SIDES;
use crate::transcript::insight::{Segment, split};
use crate::transcript::paths::is_path;
use crate::transcript::tables::{BREAK, Kind, Laid};

/// One Markdown document in `doc`'s look, keyed `key`, selectable as part of the transcript's one selection; `inset`
/// is how much narrower than the reading column it lays out (indents, box padding and rules round it).
pub fn markdown(key: &str, src: &str, doc: &Doc, inset: f32, found: Option<&Found>, cx: &RowCtx) -> El {
    render(key, src, doc, inset, Look { paths: Paths::Linked, found, shots: None, streaming: false }, cx)
}

/// `markdown` with inline code always code (the Tauri app's `PlainMarkdown`): tool bodies, task reports and peer
/// messages, whose drawn text is their source's alone.
pub fn plain(key: &str, src: &str, doc: &Doc, inset: f32, found: Option<&Found>, cx: &RowCtx) -> El {
    render(key, src, doc, inset, Look { paths: Paths::Code, found, shots: None, streaming: false }, cx)
}

/// Whether inline code naming a file draws as a link to it, the find matches a document paints (source ranges of the
/// document as drawn, its table cells' breaks in), how its images of local files draw, and whether its source is still
/// arriving.
#[derive(Clone, Copy)]
struct Look<'a> {
    paths: Paths,
    found: Option<&'a Found>,
    shots: Option<&'a Shots>,
    streaming: bool,
}

#[derive(Clone, Copy)]
enum Paths {
    Linked,
    Code,
}

fn render(key: &str, src: &str, doc: &Doc, inset: f32, look: Look<'_>, cx: &RowCtx) -> El {
    let width = cx.text_w.map(|w| (w - inset).max(size::ZERO));
    // Only a source with a `|` can hold a table, the one thing laid out to the column's width.
    if !src.contains('|') {
        return document(src, 0, &doc.style, width, look, cx).key(key).w_full();
    }
    let laid = cx.tables.laid(src, cx.md.theme_rev, |table| table_w(table, cx));
    let split = width.and_then(|w| with_wide_tables(&laid, doc, w, look, cx));
    split.unwrap_or_else(|| document(&laid.src, 0, &doc.style, width, look, cx)).key(key).w_full()
}

/// `src`, the source's bytes from `at` on, as one document.
fn document(src: &str, at: usize, style: &MarkdownStyle, width: Option<f32>, look: Look<'_>, cx: &RowCtx) -> El {
    let sized = width.map(|w| style.clone().text_width(w).prose_width(w - inline_code_pad(&cx.t)));
    let md = Markdown::new(src)
        .selectable(true)
        .scroll_wide(true)
        .wrap_code(true)
        .wrap_anywhere(true)
        .hard_breaks(true)
        .highlights(marks::markdown(look.found, at..at + src.len()));
    let paths = look.paths;
    let md = match paths {
        Paths::Linked => md.code_link(cx.t.p.accent, |code: &str| {
            let code = code.replace(BREAK, "");
            is_path(&code).then(|| code.trim().to_owned())
        }),
        Paths::Code => md,
    };
    let md = match look.shots {
        Some(shots) => hook(md, shots, cx),
        None => md,
    };
    // Streaming holds an open diagram fence back instead of drawing its source; settled documents keep their memo key.
    let md = if look.streaming { md.streaming(true).streaming_motion(false) } else { md };
    let rule = cx.t.p.border;
    md.on_link_tx(|s: &mut State, url: &str, tx: &mut Tx| s.open_link(url, tx))
        .quote_frame(move |quote, _| quote.border_sides(QUOTE_SIDES, rule))
        .render(sized.as_ref().unwrap_or(style))
        .selection_group(false)
}

/// `laid` in runs around each top-level table narrowest wider than `width`, which scrolls in a viewport of its own;
/// `None` when no table needs to.
fn with_wide_tables(laid: &Laid, doc: &Doc, width: f32, look: Look<'_>, cx: &RowCtx) -> Option<El> {
    if laid.runs.iter().all(|r| r.table_w.is_none_or(|w| w <= width)) {
        return None;
    }
    let mut above = None;
    let runs = laid.runs.iter().enumerate().map(|(n, run)| {
        let gap = above.map_or(size::ZERO, |prev| gap(prev, run.first, &doc.margins));
        above = Some(run.last);
        let src = laid.src.get(run.range.clone()).unwrap_or_default();
        let body = match run.table_w.filter(|&w| w > width) {
            Some(w) => wide(src, run.range.start, doc, w, look, cx),
            None => document(src, run.range.start, &doc.style, Some(width), look, cx).w_full(),
        };
        col().key(format!("run-{n}")).w_full().pt(gap).child(body)
    });
    Some(col().children(runs))
}

/// The narrowest the table in `src` lays out.
fn table_w(src: &str, cx: &RowCtx) -> Option<f32> {
    parse(src).iter().find_map(|b| match b {
        Block::Table(table) => Some(table_min_w(table, &cx.t)),
        _ => None,
    })
}

/// A table laid out `w` wide in a sideways viewport the column's width, its bar under it.
fn wide(src: &str, at: usize, doc: &Doc, w: f32, look: Look<'_>, cx: &RowCtx) -> El {
    let bar = bars::table(&cx.t);
    let viewport = col().key("table-scroll").w_full().scroll_x().child(document(src, at, &doc.style, Some(w), look, cx).w(w));
    viewport.scroll_bar_styled(bar).pb(bar.strip())
}

/// The space between a block ending `prev` and one starting `next`: the larger margin, but only the heading's under a
/// heading (`h2 + p { margin-top: 0 }`), as rune-kit spaces blocks inside one document.
fn gap(prev: Kind, next: Kind, m: &Margins) -> f32 {
    let (below, above) = (margins(prev, m)[1], margins(next, m)[0]);
    match (prev, next) {
        (Kind::Heading(_), Kind::Heading(_) | Kind::Rule) => below.max(above),
        (Kind::Heading(_), _) => below,
        _ => below.max(above),
    }
}

fn margins(kind: Kind, m: &Margins) -> [f32; 2] {
    match kind {
        Kind::Para => m.para,
        Kind::Heading(level) => m.heading[usize::from(level.clamp(1, 4) - 1)],
        Kind::List => m.list,
        Kind::Quote => m.quote,
        Kind::Code => m.code,
        Kind::Rule => m.rule,
        Kind::Table => m.table,
    }
}

/// A reply's text: its Markdown with each Insight callout drawn apart, its images of local files as `shots` has them
/// and the thumbnails of the image paths it names under it; `found` gives find's matches in piece `n`, and `streaming`
/// says the text is still arriving.
pub fn reply_text<'a>(
    key: &str,
    src: &str,
    found: impl Fn(usize) -> Option<&'a Found>,
    shots: Option<&Shots>,
    streaming: bool,
    cx: &RowCtx,
) -> El {
    let parts = split(src);
    let inset = cx.c.reply_inset();
    let prose =
        |key: &str, src: &str, found| render(key, src, &cx.md.prose, inset, Look { paths: Paths::Linked, found, shots, streaming }, cx);
    let text_ = match parts.as_slice() {
        [Segment::Markdown(only)] => prose(key, only, found(0)),
        _ => {
            let pieces = parts.iter().enumerate().map(|(n, part)| match part {
                Segment::Markdown(src) => prose(&format!("seg-{n}"), src, found(n)),
                Segment::Insight(src) => insight(&format!("seg-{n}"), prose("insight-body", src, found(n)), cx),
            });
            col().key(key).w_full().children(pieces)
        }
    };
    match inline_thumbs(shots, cx) {
        Some(thumbs) => col().w_full().child(text_).child(thumbs),
        None => text_,
    }
}

/// `★ Insight` over a rule in the accent at half strength, its Markdown `body`, and another rule under it.
fn insight(key: &str, body: El, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let head = row()
        .key("insight-head")
        .w_full()
        .gap(cx.c.head_gap)
        .center_y()
        .child(text("★ Insight").font(cx.t.font.t.meta_strong).color(p.accent))
        .child(rule().fill(p.insight_rule()));
    col()
        .key(key)
        .w_full()
        .py(cx.c.block)
        .child(head)
        .child(col().w_full().py(cx.c.head).child(body))
        .child(el().w_full().h(size::BORDER).fill(p.insight_rule()))
}

/// `inline` as rich text in `font`, its inline styles drawn as a document draws them, plus `extra` spans after it.
pub fn inline_text(inline: Inline, font: TextStyle, extra: Vec<Span>, cx: &RowCtx) -> El {
    let mut spans: Vec<Span> = inline.spans.iter().filter_map(|&(a, b, st)| inline_span(st, (a, b), font.size, &cx.t)).collect();
    spans.extend(extra);
    let strikes: Vec<_> = inline.spans.iter().filter(|s| s.2 == Style::Strike).map(|&(a, b, _)| (a as usize, b as usize, None)).collect();
    rich(inline.text, spans).strikes(strikes).font(font)
}
