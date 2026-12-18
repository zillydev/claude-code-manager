//! A card's header line: `▸ Name: summary`, then a task's status chip, the chips saying how it runs or whom it
//! messages, and at the right edge the files a shell command changed; a press opens or closes every part.

use ccm_domain::backend::transcript::ToolTokens;
use ccm_domain::details::{ToolTokenTier, tool_token_tier, tool_tokens_label};
use rune::{El, Span, rich, row, text};

use super::super::body::{chevron, chip, label};
use super::super::ctx::RowCtx;
use super::super::marks::paint;
use crate::state::State;
use crate::state::transcript::{FoldKey, Found};
use crate::tokens::ink::ChipTone;
use crate::tokens::{Tone, radii, size};
use crate::transcript::cards::{Card, Changes, files_label};
use crate::views::parts::button;

/// `found`: find's matches in the name and the summary.
pub fn line(card: &Card, open: bool, keys: Vec<FoldKey>, found: [Option<&Found>; 2], cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    let mut head = row()
        .key("tool")
        .label(if open { format!("Hide the {} call", card.name) } else { format!("Show the {} call", card.name) })
        .w_full()
        .px(cx.c.row_x)
        .py(cx.c.row_y)
        .center_y()
        .radius(radii::CONTROL)
        .child(chevron(open, Tone::Tool, cx))
        .child(paint(label(card.name_label(), "tool-name", f.tool_name).color(p.tool), found[0], 0, cx).pr(cx.t.space.xs + cx.t.space.xxs))
        .child(paint(
            label(card.summary.clone(), "tool-summary", f.meta).color(p.muted).truncate().shrink().min_w(size::ZERO),
            found[1],
            0,
            cx,
        ));
    if let Some(status) = &card.status {
        head = head.child(status_chip(status, cx).ml(cx.t.space.sm));
    }
    if !card.chips.is_empty() {
        let chips = card.chips.iter().enumerate().map(|(i, c)| chip(&format!("chip-{i}"), c.clone(), p.plain_pair(), cx));
        head = head.child(row().key("chips").ml(cx.t.space.sm).gap(cx.t.space.xs).center_y().children(chips));
    }
    head = head.child(rune::el().grow(size::FILL));
    match (&card.changes, card.tokens) {
        (Some(ch), Some(tok)) => {
            head = head
                .child(badge(ch, cx).pl(cx.c.bubble_x))
                .child(label("·", "tool-tokens-sep", f.meta).color(p.dim).px(cx.t.space.xs))
                .child(tokens_badge(tok, cx));
        }
        (Some(ch), None) => {
            head = head.child(badge(ch, cx).pl(cx.c.bubble_x));
        }
        (None, Some(tok)) => {
            head = head.child(tokens_badge(tok, cx).pl(cx.c.bubble_x));
        }
        (None, None) => {}
    }
    button(head).hover_fill(p.hover).on_press(move |s: &mut State| s.set_folds(keys.clone(), !open))
}

/// `+4.2k` or `~6.8k` at the header's right edge, coloured by severity tier.
fn tokens_badge(tok: ToolTokens, cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    let (font, color) = match tool_token_tier(tok.tokens) {
        ToolTokenTier::Small => (f.tabular, p.dim),
        ToolTokenTier::Normal => (f.tabular, p.muted),
        ToolTokenTier::Warning => (f.tabular_medium, p.warning),
        ToolTokenTier::Danger => (f.tabular_strong, p.danger),
    };
    label(tool_tokens_label(tok.tokens, tok.exact), "tool-tokens", font).color(color)
}

/// A task's status, coloured by what it says; a deleted task's struck through.
fn status_chip(status: &str, cx: &RowCtx) -> El {
    let says = status.replace('_', " ");
    let pair = cx.t.p.status_pair(ChipTone::of(status));
    if status != "deleted" {
        return chip("status", says, pair, cx);
    }
    let end = says.len();
    let struck = text(says).font(cx.t.font.t.chip).color(pair.ink).strikes(vec![(0, end, None)]);
    row().key("status").px(cx.c.chip_x).radius(radii::CONTROL).border(size::BORDER, pair.edge).child(struck)
}

/// `2 files +3 −1` at the header's right edge.
fn badge(ch: &Changes, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let files = format!("{} ", files_label(ch.count()));
    let added = format!("+{}", ch.added());
    let all = format!("{files}{added} −{}", ch.removed());
    let (a, b) = (files.len(), files.len() + added.len());
    let spans = vec![Span::new(a, b).color(p.assistant), Span::new(b + 1, all.len()).color(p.danger)];
    rich(all, spans).key("changes").font(cx.t.font.t.meta).color(p.muted)
}
