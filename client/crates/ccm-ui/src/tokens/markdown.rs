//! The transcript's Markdown looks, built from the theme as the Tauri app's `prose prose-sm` and `index.css` overrides
//! draw them, and the `Kit` a `DiffView` draws its tints from. Prose margins are in ems of the body (the typography
//! plugin's), so they scale with the font size; every colour comes from the palette.

use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use rune::{Color, Span, TextStyle};
use rune_kit::markdown::{Style, Table};
use rune_kit::syntax::{Syntax as Kind, SyntaxTheme};
use rune_kit::{Kit, MarkdownStyle};

use super::transcript::QUOTE_RULE;
use super::{Theme, radii, size};

/// The Markdown looks a transcript row draws with, built once per theme.
#[derive(Clone, Debug)]
pub struct Styles {
    /// A reply's body.
    pub prose: Doc,
    /// A slash command's output and an open ∴ line: every colour the dim text (`chat-output-prose`).
    pub muted: Doc,
    /// A tool's or task's prose body and a peer message's (`PROSE_BOX`).
    pub prose_box: Doc,
    /// A question option's preview (`PlainMarkdown` in `text-xs`, no `prose` class): its code blocks plain mono text,
    /// never a framed box inside the preview's own.
    pub preview: Doc,
    /// A hash of the theme these were built for: a row's memo version holds it, so a theme change rebuilds rows.
    pub theme_rev: u64,
}

/// One Markdown look and the margins it spaces its blocks by, which a document split around a wide table keeps.
#[derive(Clone, Debug)]
pub struct Doc {
    pub style: MarkdownStyle,
    pub margins: Margins,
}

/// Each block kind's (top, bottom) margin, collapsed between neighbours as CSS margins are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Margins {
    pub para: [f32; 2],
    /// h1 to h4.
    pub heading: [[f32; 2]; 4],
    pub code: [f32; 2],
    pub list: [f32; 2],
    pub quote: [f32; 2],
    pub rule: [f32; 2],
    pub table: [f32; 2],
}

impl Margins {
    fn prose(em: f32) -> Margins {
        Margins {
            para: [em * P_EM; 2],
            heading: HEADING_EM.map(|(top, bottom)| [em * top, em * bottom]),
            code: [em * CODE_MARGIN_EM; 2],
            list: LIST_MARGIN,
            quote: QUOTE_MARGIN,
            rule: RULE_MARGIN,
            table: [em * TABLE_MARGIN_EM; 2],
        }
    }

    fn apply(&self, style: MarkdownStyle) -> MarkdownStyle {
        let [[pt, pb], [ct, cb], [lt, lb], [qt, qb], [rt, rb], [tt, tb]] =
            [self.para, self.code, self.list, self.quote, self.rule, self.table];
        // An image alone in its paragraph is the paragraph's block (`PathImage`'s `my-2` collapses into its margins).
        let style = style.paragraph_margin(pt, pb).image_margin(pt, pb).code_margin(ct, cb).list_margin(lt, lb);
        let style = style.quote_margin(qt, qb).rule_margin(rt, rb);
        (1u8..).zip(self.heading).fold(style.table_margin(tt, tb), |s, (level, [top, bottom])| s.heading_margin(level, top, bottom))
    }
}

/// rune-kit's own list, quote and rule margins in points, named so a split document spaces by the same.
const LIST_MARGIN: [f32; 2] = [8.0, 12.0];
const QUOTE_MARGIN: [f32; 2] = [16.0, 16.0];
const RULE_MARGIN: [f32; 2] = [32.0, 32.0];

/// `prose-sm`'s margins in ems of the 12.25 body: a paragraph's, a list's indent and item gap, a quote's padding, a
/// code block's and a table's.
const P_EM: f32 = 8.0 / 7.0;
const LIST_INDENT_EM: f32 = 11.0 / 7.0;
const LIST_GAP_EM: f32 = 2.0 / 7.0;
const QUOTE_PAD_EM: f32 = 1.111;
const CODE_MARGIN_EM: f32 = 10.0 / 7.0;
const TABLE_MARGIN_EM: f32 = 12.0 / 7.0;
/// Headings' (top, bottom) margins in ems of the body: h1 0/21, h2 28/14, h3 24.5/7, h4 17.5/7.
const HEADING_EM: [(f32, f32); 4] = [(0.0, 12.0 / 7.0), (16.0 / 7.0, 8.0 / 7.0), (2.0, 4.0 / 7.0), (10.0 / 7.0, 4.0 / 7.0)];
/// A code block's padding (`py-2 px-3` at its `text-xs`), a table cell's (0.8 × 0.4 em of `text-xs`).
const CODE_PAD_EM: (f32, f32) = (1.0, 2.0 / 3.0);
const CELL_PAD_EM: (f32, f32) = (0.8, 0.4);
/// Inline code: 0.85 em, semibold, padded 0.35 em either side.
const INLINE_CODE_SCALE: f32 = 0.85;
const INLINE_CODE_PAD_EM: f32 = 0.35;
const SEMIBOLD: f32 = 600.0;
/// A GFM task's box: the browser's 13-point checkbox, its 4-point left margin, inside the list's indent so each level
/// is as wide as rune-kit's layout counts it.
const TASK_BOX: f32 = 13.0;
const TASK_LEFT: f32 = 4.0;
/// `PROSE_BOX`'s blocks sit 0.375 em apart (5.25 at 14), its headings 0.75 em under the block above and 0.25 em over
/// the next.
const BOX_BLOCK_EM: f32 = 0.375;
const BOX_HEADING_EM: (f32, f32) = (0.75, 0.25);

/// The transcript's Markdown looks for `t`, cached per theme on this thread (a view builds rows every run).
pub fn styles(t: &Theme) -> Arc<Styles> {
    thread_local! {
        static CACHE: RefCell<Option<(Theme, Arc<Styles>)>> = const { RefCell::new(None) };
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((theme, styles)) = cache.as_ref()
            && theme == t
        {
            return Arc::clone(styles);
        }
        let built = Arc::new(build(t));
        *cache = Some((*t, Arc::clone(&built)));
        built
    })
}

fn build(t: &Theme) -> Styles {
    let margins = Margins::prose(t.font.t.prose.size);
    let prose = margins.apply(base(t));
    let muted = prose.clone().text(t.p.muted).muted(t.p.muted).code_block_text(t.p.muted).inline_code_text(t.p.muted);
    let size = t.font.t.prose_box.size;
    let (top, bottom) = BOX_HEADING_EM;
    let heading = t.font.t.prose_box;
    let box_margins =
        Margins { para: [size * BOX_BLOCK_EM; 2], code: [size * BOX_BLOCK_EM; 2], heading: [[size * top, size * bottom]; 4], ..margins };
    let mut prose_box = box_margins.apply(prose.clone().body_font(t.font.t.prose_box));
    for level in 1..=4 {
        prose_box = prose_box.heading_font(level, rune::TextStyle { weight: SEMIBOLD, ..heading });
    }
    let mut h = DefaultHasher::new();
    format!("{t:?}").hash(&mut h);
    let doc = |style, margins| Doc { style, margins };
    let preview = box_margins.apply(
        prose_box
            .clone()
            .body_font(t.font.t.meta)
            .code_block(Color::TRANSPARENT, Color::TRANSPARENT)
            .code_block_padding(size::ZERO, size::ZERO)
            .code_block_radius(size::ZERO),
    );
    Styles {
        prose: doc(prose, margins),
        muted: doc(muted, margins),
        prose_box: doc(prose_box, box_margins),
        preview: doc(preview, box_margins),
        theme_rev: h.finish(),
    }
}

/// Inline code's padding either side. Rune widens a line by up to this much to keep a pill's closing pad with its last
/// word, so prose lays out this much inside its column.
pub fn inline_code_pad(t: &Theme) -> f32 {
    t.font.t.prose.size * INLINE_CODE_SCALE * INLINE_CODE_PAD_EM
}

fn base(t: &Theme) -> MarkdownStyle {
    let (p, f) = (t.p, &t.font.t);
    let em = f.prose.size;
    let xs = f.code_block.size;
    let mut style = MarkdownStyle::neutral(p.dark)
        .text(p.text)
        .muted(p.muted)
        .link(p.accent)
        .link_underline(Color::TRANSPARENT)
        .link_hover(p.accent)
        .inline_code_bg(p.surface)
        .inline_code_text(p.text)
        .inline_code_font(INLINE_CODE_SCALE, SEMIBOLD)
        .inline_code_pad(inline_code_pad(t))
        .code_block(p.bg, p.border)
        .code_block_padding(xs * CODE_PAD_EM.0, xs * CODE_PAD_EM.1)
        .code_block_radius(radii::MEDIUM)
        .code_block_font(f.code_block)
        .code_block_text(p.text)
        .plain_code_text(p.text)
        .list(em * LIST_INDENT_EM, em * LIST_GAP_EM)
        .task_checkbox(TASK_BOX, radii::CONTROL, TASK_LEFT, None, p.accent, p.on_accent, Color::TRANSPARENT, p.border)
        // The rule is the quote frame's border (`views::transcript::prose`): rune-kit's rule is a leaf as tall as the
        // quote, which Rune's scroll anchor would hold in place of the text the reader sees.
        .quote(p.border, size::ZERO, QUOTE_RULE + em * QUOTE_PAD_EM, p.text)
        .rule(p.border)
        .body_font(f.prose)
        .strong_weight(SEMIBOLD)
        .wide_fade(0.0)
        .table(p.border, p.surface)
        .table_outline(Some(p.border))
        .table_column_rules(Some(p.border))
        .table_header_text(p.text)
        .table_header_weight(SEMIBOLD)
        .table_font(f.table)
        .table_cell_padding(xs * CELL_PAD_EM.0, xs * CELL_PAD_EM.1)
        .table_flush_left(false)
        .table_full_width(true)
        .table_scroll_bar(p.thumb, p.thumb_hover)
        // A ```mermaid diagram sits on a code block's card, its labels in the reply's type so they follow its size.
        .diagram_surface(p.bg, p.border, p.surface)
        .diagram(p.surface, p.border, p.muted)
        .diagram_hover(p.text, false)
        .diagram_font(f.prose)
        // A ```diff fence is highlighted as `index.css`'s hljs colours it: coloured lines, no fill.
        .diff(Color::TRANSPARENT, Color::TRANSPARENT)
        .diff_text(p.syn.tag, p.danger)
        .diff_hunk(p.syn.constant)
        .syntax_theme(syntax(t))
        .selection(p.text_selection)
        .highlight_bg(p.match_bg)
        .highlight_ring(None)
        .highlight_current_bg(p.find_active)
        .highlight_current_fg(Some(p.find_active_text))
        .highlight_current_ring(None);
    for (level, font) in (1u8..).zip(f.heading) {
        style = style.heading_font(level, font);
    }
    style
}

/// The span one of Markdown's inline styles draws over `a..b` in a one-line run of `size` text (a collapsed ∴, a
/// narration), as `base` draws it in a document; `None` for a style a span cannot carry (strikes go on the El).
pub fn inline_span(style: Style, (a, b): (u32, u32), size: f32, t: &Theme) -> Option<Span> {
    let span = Span::new(a as usize, b as usize);
    match style {
        Style::Strong => Some(span.weight(SEMIBOLD)),
        Style::Em => Some(span.italic()),
        Style::Code => {
            let code = size * INLINE_CODE_SCALE;
            Some(span.mono().size(code).weight(SEMIBOLD).bg(t.p.surface, code * INLINE_CODE_PAD_EM))
        }
        Style::Link => Some(span.color(t.p.accent)),
        Style::CodePad | Style::Strike | Style::Math => None,
    }
}

/// How much wider than its measure a split-out wide table lays out: rune-kit sizes inline code's padding in the code
/// font, which `inline_span` leaves to the cell's, and rounds each column a hair up.
const TABLE_SLOP: f32 = 4.0;
/// rune-kit's outline around a table, inside its frame on either side.
const TABLE_OUTLINE: f32 = 0.5;
/// rune-kit's table cells set figures at one width.
const TABULAR: &str = "'tnum' 1";

/// The narrowest `table` lays out, as rune-kit's automatic table layout measures it: each column its widest cell's
/// longest unbreakable run (the header's at the header weight) plus the cell padding, and the outline either side.
pub fn table_min_w(table: &Table, t: &Theme) -> f32 {
    let f = t.font.t.table;
    let body = TextStyle { features: if f.features.is_empty() { TABULAR } else { f.features }, ..f };
    let head = TextStyle { weight: SEMIBOLD, ..body };
    let n = table.align.len().max(table.head.len());
    let mut cols = vec![0.0f32; n];
    let rows = std::iter::once((&table.head, head)).chain(table.rows.iter().map(|r| (r, body)));
    for (cells, font) in rows {
        for (w, cell) in cols.iter_mut().zip(cells).filter(|(_, c)| !c.text.is_empty()) {
            let spans: Vec<Span> = cell.spans.iter().filter_map(|&(a, b, st)| inline_span(st, (a, b), font.size, t)).collect();
            *w = w.max(rune::text::content_widths(&cell.text, &spans, font).0);
        }
    }
    let pad = 2.0 * t.font.t.code_block.size * CELL_PAD_EM.0;
    cols.iter().map(|w| w + pad).sum::<f32>() + 2.0 * TABLE_OUTLINE + TABLE_SLOP
}

/// highlight.js's classes as `index.css` colours them, onto rune-kit's token kinds.
pub fn syntax(t: &Theme) -> SyntaxTheme {
    let s = t.p.syn;
    [
        (Kind::Keyword, s.keyword),
        (Kind::Type, s.keyword),
        (Kind::Function, s.func),
        (Kind::Heading, s.func),
        (Kind::String, s.string),
        (Kind::Regex, s.string),
        (Kind::Comment, s.comment),
        (Kind::Number, s.constant),
        (Kind::Variable, s.constant),
        (Kind::Attribute, s.constant),
        (Kind::Property, s.constant),
        (Kind::Operator, s.constant),
        (Kind::Link, s.tag),
        (Kind::Inserted, s.tag),
        (Kind::Deleted, t.p.danger),
        (Kind::Punctuation, t.p.text),
        (Kind::Parameter, t.p.text),
    ]
    .into_iter()
    .fold(SyntaxTheme::neutral(t.p.dark), |theme, (kind, c)| theme.with(kind, c))
}

/// The `Kit` a tool card's `DiffView` draws with: the tool body's fill, the palette's text, and the palette's added and
/// deleted hues. One hue draws a side's wash, bar and line numbers, so it stays Tauri's marker colour (a hue whose wash
/// matched Tauri's line tint would fall outside sRGB and turn the bar and numbers maroon).
pub fn diff_kit(t: &Theme) -> Kit {
    let p = t.p;
    let mut kit = Kit::neutral(p.dark);
    let c = &mut kit.c;
    // The file header is on the box's own fill: the Tauri heading is a line in the box, not a band.
    (c.bg_base, c.layer_01, c.text_base, c.text_muted, c.text_faint) = (p.tool_body, p.tool_body, p.text, p.muted, p.dim);
    (c.border_muted, c.border_weak, c.border_base) = (p.border, p.border, p.border);
    (c.success.icon, c.success.fg, c.danger.icon, c.danger.fg) = (p.assistant, p.assistant, p.danger, p.danger);
    kit
}
