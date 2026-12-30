//! An answered question on the user's side, or one Codex posted on its own: a bubble at the right (left for Codex's), a section per question (its header in small
//! capitals, the question, thumbnails of the images it names, every option with the picked ones filled in the accent, a picked option's preview under it,
//! a typed answer), or the outcome when none was answered. Find's matches paint on each row.

use std::collections::HashMap;
use std::ops::Range;

use rune::{El, Span, TextStyle, col, rich, row, text};

use super::super::body::selectable;
use super::super::ctx::RowCtx;
use super::super::marks::paint_part;
use super::images::{Edge, strip_with_sources};
use crate::state::transcript::{Found, Shots};
use crate::tokens::glyphs::{CHECK_HEAVY, CIRCLE, PEN_LINE, SQUARE};
use crate::tokens::transcript::{ASK_ICON, BUBBLE_MAX, INLINE_THUMB_MAX_H, LEFT_RULE, TOP_RULE};
use crate::tokens::typography::MEDIUM;
use crate::tokens::{radii, size};
use crate::transcript::cards::{AskItem, AskReply, AskRow, outcome_text};
use crate::views::parts::glyph;

/// Where each row's text sits in the bubble's find text, and that text's matches.
struct Rows<'a> {
    at: HashMap<AskRow, Range<usize>>,
    found: Option<&'a Found>,
}

impl Rows<'_> {
    /// `el`, drawing row `row`'s text, with the matches in it painted.
    fn paint(&self, el: El, row: AskRow, cx: &RowCtx) -> El {
        match self.at.get(&row) {
            Some(r) => paint_part(el, self.found, r.clone(), cx),
            None => el,
        }
    }
}

pub fn answer(reply: &AskReply, found: Option<&Found>, shots: Option<&Shots>, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let rows = Rows { at: reply.spans(), found };
    let mut bubble = col()
        .key("answer")
        .shrink()
        .radius(radii::CARD)
        .border(size::BORDER, p.border)
        .fill(p.surface)
        .px(cx.c.bubble_x)
        .py(cx.c.bubble_y + cx.t.space.xxs);
    let count = reply.items.len() + usize::from(reply.outcome.is_some());
    // Each file draws once, under the first question naming it.
    let mut drawn: Vec<String> = Vec::new();
    for (i, it) in reply.items.iter().enumerate() {
        let before = drawn.len();
        let (named, mut thumbs) = (it.images(), Vec::new());
        for (path, thumb, source) in shots.iter().flat_map(|s| &s.inline) {
            if !drawn.contains(path) && named.contains(path) {
                drawn.push(path.clone());
                thumbs.push((thumb.clone(), *source));
            }
        }
        let images = strip_with_sources(&thumbs, before, "question-images", Edge::Start, INLINE_THUMB_MAX_H, cx);
        bubble = bubble.child(divided(item(it, i, images, &rows, cx), i, count, cx));
    }
    if let Some(o) = &reply.outcome {
        let says = text(outcome_text(o).to_owned()).key("outcome").font(cx.t.font.t.bubble.italic()).color(p.muted);
        bubble = bubble.child(divided(selectable(rows.paint(says, AskRow::Outcome, cx), cx), reply.items.len(), count, cx));
    }
    let side = col().key("side").w_frac(BUBBLE_MAX);
    if reply.posted {
        return row().key("ask-posted").w_full().py(cx.c.bubble_x).child(side.items_start().child(bubble));
    }
    row().key("ask-answer").w_full().justify_end().py(cx.c.bubble_x).child(side.items_end().child(bubble))
}

/// Section `i` of `count`, a rule over every one but the first (`divide-y`), padded but at the bubble's edges.
fn divided(inner: El, i: usize, count: usize, cx: &RowCtx) -> El {
    let pad = cx.t.space.sm;
    let mut c = col().w_full().pt(if i == 0 { size::ZERO } else { pad }).pb(if i + 1 == count { size::ZERO } else { pad }).child(inner);
    if i > 0 {
        c = c.border_sides(TOP_RULE, cx.t.p.border);
    }
    c
}

fn item(it: &AskItem, i: usize, images: Option<El>, rows: &Rows<'_>, cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    let mut c = col().key(format!("question-{i}")).w_full();
    if !it.header.is_empty() {
        let head = text(it.header_text()).key("header").font(f.detail_caps).color(p.muted);
        c = c.child(rows.paint(head, AskRow::Header(i), cx).pb(cx.t.space.xxs));
    }
    let question = text(it.question.clone()).key("question").font(TextStyle { weight: MEDIUM, ..f.bubble }).color(p.text).wrap_anywhere();
    c = c.child(selectable(rows.paint(question, AskRow::Question(i), cx), cx).pb(cx.t.space.xs + cx.t.space.xxs));
    c = c.children(images.map(|strip| strip.pt(size::ZERO).pb(cx.t.space.sm)));
    let mut options = col().key("options").w_full().gap(cx.t.space.xs);
    for (j, o) in it.options.iter().enumerate() {
        let mark = if o.picked {
            &CHECK_HEAVY
        } else if it.multi {
            &SQUARE
        } else {
            &CIRCLE
        };
        let says = o.says();
        let ink = if o.picked { p.accent } else { p.muted };
        let mut spans = vec![];
        if o.picked {
            spans.push(Span::new(0, o.label.len()).weight(MEDIUM));
        }
        if !o.description.is_empty() {
            spans.push(Span::new(o.label.len(), says.len()).color(p.described(ink)));
        }
        let label = rich(says, spans).key("label").font(f.bubble).color(ink).wrap_anywhere();
        let label = selectable(rows.paint(label, AskRow::Option(i, j), cx), cx);
        let mut opt = col().key(format!("option-{j}")).w_full().child(answer_row(mark, o.picked, label, cx));
        if !o.preview.is_empty() {
            let pre = text(o.preview.clone()).key("preview").font(f.mono_body).color(p.muted).wrap_anywhere();
            let pre = col()
                .ml(cx.c.slot + cx.c.slot)
                .mt(cx.t.space.xs)
                .pl(cx.t.space.sm)
                .border_sides(LEFT_RULE, p.border)
                .child(selectable(rows.paint(pre, AskRow::Preview(i, j), cx), cx));
            opt = opt.child(pre);
        }
        options = options.child(opt);
    }
    if !it.typed.is_empty() {
        let typed = text(it.typed.clone()).key("typed").font(f.bubble).color(p.text).wrap_anywhere();
        let typed = selectable(rows.paint(typed, AskRow::Typed(i), cx), cx);
        options = options.child(answer_row(&PEN_LINE, true, typed, cx));
    }
    c.child(options)
}

/// A row of an answer: its mark centred on the first line, then what it says; a picked one filled.
fn answer_row(mark: &'static rune::Icon, picked: bool, says: El, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let ink = if picked { p.accent } else { p.muted };
    let slot = row().key("mark").w(cx.c.slot).h(cx.t.font.t.bubble.line_height).center().child(glyph(mark, ASK_ICON).color(ink));
    let r = row().key("row").w_full().gap(cx.t.space.sm).px(cx.t.space.sm).py(cx.t.space.xs).radius(radii::MEDIUM).child(slot);
    let r = if picked { r.fill(p.ask_picked()) } else { r };
    r.child(says.shrink())
}
