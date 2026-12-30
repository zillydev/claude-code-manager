//! A reply, full width at the left: `model effort time ⚑` and its hover actions over its blocks, indented: Markdown
//! text, `∴` lines that open to the whole summary, Claude's narration with its `· summary`, and tool calls.

use crate::WindowShell;
use ccm_domain::backend::transcript::Block;
use rune::{El, Span, col, row, text};

use super::actions::{Hang, slot};
use super::body::{chevron, label, time_and_flag};
use super::cards;
use super::ctx::RowCtx;
use super::embed::Embed;
use super::marks::{paint, paint_first_line};
use super::prose::{inline_text, markdown, reply_text};
use crate::chat::model::model_title;
use crate::state::transcript::{FoldKey, Found, Part, Row, TurnRow};
use crate::tokens::{Tone, radii, size};
use crate::transcript::find::{Field, SegId};
use crate::transcript::inline::{first_line, paragraphs};
use crate::views::parts::button;

/// A reply's head over `body` (its `body` from the index its first block holds in the turn), and a settled reply's
/// context footer under it.
pub fn reply(row_: &Row, tr: &TurnRow, model: Option<&str>, effort: Option<&str>, body: El, cx: &RowCtx, embed: &dyn Embed) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    let mut head = row().key("head").gap(cx.c.head_gap).pl(cx.c.indent).pb(cx.c.head).center_y();
    if let Some(m) = model.filter(|m| !m.is_empty()) {
        head = head.child(label(model_title(&cx.models, m), "model", f.meta_strong).color(p.assistant));
    }
    if let Some(e) = effort.filter(|e| !e.is_empty()) {
        head = head.child(label(e, "effort", f.meta).color(p.muted));
    }
    head = head.children(time_and_flag(&tr.time, f.tabular, tr.bookmarked, cx)).child(slot(embed.actions(row_, cx), Hang::Right, cx));
    let footer = tr
        .footer()
        .map(|c| row().key("context-footer").pl(cx.c.indent).pt(cx.t.space.xs).child(label(c, "context-tokens", f.tabular).color(p.muted)));
    col().w_full().child(head).child(body).children(footer)
}

/// A reply's drawn blocks under its indent, each keyed by its index in the turn (`blocks` start at index `base`), prose
/// and tool calls at their own gaps.
pub fn body(row_: &Row, tr: &TurnRow, blocks: &[Block], base: usize, cx: &RowCtx, embed: &dyn Embed) -> El {
    let mut body = col().key("blocks").w_full().pl(cx.c.indent);
    let mut prose_above = None;
    for &at in &tr.blocks {
        let Some(block) = at.checked_sub(base).and_then(|k| blocks.get(k)) else { continue };
        let stamp = tr
            .block_time(at)
            .map(|t| row().key("block-time-row").pb(cx.c.head).child(label(t, "block-time", cx.t.font.t.tabular).color(cx.t.p.dim)));
        let gap = if stamp.is_some() {
            cx.c.bubble_x
        } else {
            match prose_above {
                None => size::ZERO,
                Some(true) => cx.c.block,
                Some(false) => cx.c.tool,
            }
        };
        prose_above = Some(!matches!(block, Block::ToolCall { .. }));
        body = body.child(col().key(format!("b{at}")).w_full().pt(gap).children(stamp).child(block_el(row_, tr, at, block, cx, embed)));
    }
    body
}

fn block_el(row_: &Row, tr: &TurnRow, at: usize, block: &Block, cx: &RowCtx, embed: &dyn Embed) -> El {
    match block {
        Block::Text { text } => {
            let found = |doc| tr.found(SegId { block: Some(at), field: Field::Reply, doc });
            reply_text("text", text, found, tr.shots(at), tr.streams(at), (&row_.id, at), cx)
        }
        Block::Thinking { text, .. } => thinking(row_, tr, at, text, cx),
        Block::Narration { text } => narration(text, tr.found(SegId::new(Some(at), Field::Narration)), cx),
        Block::ToolCall { .. } => tr.card(at).map_or_else(col, |card| cards::call(row_, tr, at, card, cx, embed)),
    }
}

/// A `∴` line: one clipped line of the summary, or the whole of it once opened; a press toggles it.
fn thinking(row_: &Row, tr: &TurnRow, at: usize, src: &str, cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    let open = tr.is_open(Some(at), Part::Thinking);
    let key = FoldKey::new(&row_.id, Some(at), Part::Thinking);
    let mark = row().key("mark").child(chevron(open, Tone::Muted, cx)).child(label("∴", "therefore", f.bubble).color(p.muted));
    let found = tr.found(SegId::new(Some(at), Field::Thinking));
    let says_ = if open {
        // The `∴` mark taken at a full em.
        let inset = cx.c.thinking_inset(f.bubble.size);
        markdown("summary", src.trim(), &cx.md.muted, inset, found, cx).grow(size::FILL).min_w(size::ZERO)
    } else {
        let line = first_line(src.trim());
        let len = line.text.len();
        let says_ = inline_text(line, f.bubble, vec![], cx).key("summary").color(p.muted).truncate();
        paint_first_line(says_, found, len, cx).grow(size::FILL).min_w(size::ZERO)
    };
    button(
        row()
            .key("thinking")
            .label(if open { "Hide the reasoning summary" } else { "Show the reasoning summary" })
            // Its hover fill bleeds left by its padding (`-mx-2 px-2`), so the ▸ starts where the reply's text does.
            .ml(-cx.c.row_x)
            .self_stretch()
            .gap(cx.c.chip_x)
            .px(cx.c.row_x)
            .py(cx.t.space.xxs)
            .radius(radii::CONTROL)
            .hover_fill(p.hover),
    )
    .on_press(move |s: &mut WindowShell| s.session_mut().set_fold(key.clone(), !open))
    .child(mark)
    .child(says_)
}

/// Claude's narration: its Markdown with its paragraphs flowing on, then ` · summary` small in the thinking colour.
fn narration(src: &str, found: Option<&Found>, cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    let tail = " · summary";
    let Some(mut body) = paragraphs(src.trim()) else {
        let tail = text(tail.trim_start()).key("tail").font(f.narration).color(p.thinking);
        let body = markdown("body", src.trim(), &cx.md.prose, cx.c.reply_inset(), found, cx);
        return col().key("narration").w_full().child(body).child(tail);
    };
    let at = body.text.len();
    body.text.push_str(tail);
    let end = body.text.len();
    let tail = vec![Span::new(at, end).color(p.thinking).size(f.narration.size)];
    let says = inline_text(body, f.prose, tail, cx).key("narration").color(p.text).wrap_anywhere();
    paint(says, found, 0, cx).selectable(true).selection_color(p.text_selection)
}
