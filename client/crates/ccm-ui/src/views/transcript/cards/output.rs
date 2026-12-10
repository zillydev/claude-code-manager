//! A card's result body (`ToolCall.tsx`'s `RESULT_BODIES`): one dim line, a report as Markdown in the prose box, or
//! terminal text in its colours (red when the call failed) with the images the tool returned under it; and
//! `(no result)` for a call that never got one.

use rune::{El, col, text};

use super::super::body::{cut, selectable, sized, terminal, tool_box};
use super::super::ctx::RowCtx;
use super::super::marks::paint;
use super::super::prose::plain;
use super::Sizing;
use super::images::strip;
use super::input::fit;
use crate::state::transcript::{Found, Thumb};
use crate::tokens::Tone;
use crate::tokens::transcript::{LEFT_RULE, THUMB_MAX_H};
use crate::transcript::cards::Output;

/// The body of `out`, `lines` long, with the images the tool returned and find's matches painted.
pub fn body(out: &Output, lines: usize, thumbs: Vec<Thumb>, s: Sizing, found: Option<&Found>, cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    let mark = |el: El| paint(el, found, 0, cx);
    match out {
        Output::Line(says) => {
            let t = text(says.clone()).key("result").font(f.meta).color(p.muted).wrap_anywhere();
            col().key("output").w_full().px(cx.c.row_x).py(cx.t.space.xxs).mb(cx.t.space.xs).child(selectable(mark(t), cx))
        }
        Output::Prose(md) => {
            let body = |limit| {
                tool_box("output-box", plain("report", &cut(md, limit), &cx.md.prose_box, cx.c.card_inset(), found, cx), cx)
                    .border_sides(LEFT_RULE, p.border)
            };
            sized(fit("output", lines, f.prose_box.line_height, s, cx), body, cx)
        }
        Output::Terminal { text: raw, error } => {
            let tone = if *error { Tone::Danger } else { Tone::Muted };
            let rule = if *error { p.danger } else { p.border };
            let body = |limit| {
                // An empty result is an empty `<pre>`: no line, only the box's padding.
                let says = (!raw.is_empty()).then(|| {
                    selectable(mark(terminal(&cut(raw, limit), f.mono_body, tone, cx).key("result").wrap_anywhere()), cx).w_full()
                });
                let inner = col().w_full().children(says).children(strip(&thumbs, 0, "result-images", THUMB_MAX_H, cx));
                tool_box("output-box", inner, cx).border_sides(LEFT_RULE, rule)
            };
            sized(fit("output", lines, f.mono_body.line_height, s, cx), body, cx)
        }
    }
}

/// An open result slot with nothing in it.
pub fn none(cx: &RowCtx) -> El {
    let t = text("(no result)").key("no-result").font(cx.t.font.t.meta.italic()).color(cx.t.p.muted);
    col().key("output").w_full().px(cx.c.bubble_x).py(cx.t.space.xs + cx.t.space.xxs).child(t)
}
