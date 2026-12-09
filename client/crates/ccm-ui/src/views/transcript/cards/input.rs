//! A card's input body (`ToolCall.tsx`'s `INPUT_BODIES`): Markdown prose or a checklist in the prose box, a diff, a
//! shell snippet (dim italic `#` notes over the script highlighted as bash), a question card (picks in the accent,
//! colour only), or JSON; each in a box ruled in the tool colour, as tall as the mode lets it.

use rune::{El, Span, rich, text};
use rune_kit::syntax::Highlighter;

use super::super::body::{Sized, cut, selectable, sized, tool_box};
use super::super::ctx::RowCtx;
use super::super::embed::Embed;
use super::super::marks::paint;
use super::super::prose::plain;
use super::Sizing;
use super::diff;
use crate::state::transcript::Found;
use crate::tokens::ink::Ground;
use crate::tokens::markdown::syntax;
use crate::tokens::transcript::{LEFT_RULE, RULE_W};
use crate::tokens::typography::MEDIUM;
use crate::transcript::cards::{AskKind, AskLine, Input, ShellLine};

/// The body of `input`, `lines` long, with find's matches in it painted (in a diff, on its heading alone).
pub fn body(input: &Input, lines: usize, s: Sizing, embed: &dyn Embed, found: Option<&Found>, cx: &RowCtx) -> El {
    let f = &cx.t.font.t;
    let mark = |el: El| paint(el, found, 0, cx);
    match input {
        Input::Diff(d) => diff::edit(d, s, embed, found, cx),
        Input::Prose(md) => prose(md, lines, s, found, cx),
        Input::Checklist(_) => prose(input.drawn().source(), lines, s, found, cx),
        Input::Shell(lines) => {
            let body = |limit: Option<usize>| ruled(mark(shell(&lines[..limit.unwrap_or(lines.len()).min(lines.len())], cx)), cx);
            sized(fit("input", lines.len(), f.mono_body.line_height, s, cx), body, cx)
        }
        Input::Ask(lines) => {
            let body = |limit: Option<usize>| ruled(mark(ask(&lines[..limit.unwrap_or(lines.len()).min(lines.len())], cx)), cx);
            sized(fit("input", lines.len(), f.mono_body.line_height, s, cx), body, cx)
        }
        Input::Json(json) => {
            let body = |limit| {
                let t = text(cut(json, limit).into_owned()).key("json").font(f.mono_body).color(cx.t.p.text).wrap_anywhere();
                ruled(selectable(mark(t), cx), cx)
            };
            sized(fit("input", lines, f.mono_body.line_height, s, cx), body, cx)
        }
    }
}

/// Markdown in the prose box.
fn prose(md: &str, lines: usize, s: Sizing, found: Option<&Found>, cx: &RowCtx) -> El {
    let body = |limit| ruled(plain("prose", &cut(md, limit), &cx.md.prose_box, cx.c.card_inset(), found, cx), cx);
    sized(fit("input", lines, cx.t.font.t.prose_box.line_height, s, cx), body, cx)
}

/// A part's sizing for a body `lines` long, drawn on the tool body's fill in a box ruled at its left.
pub fn fit<'a>(key: &'a str, lines: usize, line_h: f32, s: Sizing, cx: &RowCtx) -> Sized<'a> {
    let (below, ground, rule) = (cx.t.space.xs, Ground::ToolBody, RULE_W);
    Sized { key, lines, height: s.height, scroll_px: s.scroll_px, lifted: s.lifted, lift: s.lift, ground, line_h, below, rule }
}

/// An input's box, ruled in the tool colour at its left.
fn ruled(inner: El, cx: &RowCtx) -> El {
    tool_box("input-box", inner, cx).border_sides(LEFT_RULE, cx.t.p.tool)
}

/// The notes dim and italic, the script in the theme's syntax colours.
fn shell(lines: &[ShellLine], cx: &RowCtx) -> El {
    let p = cx.t.p;
    let all = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    let mut spans = Vec::new();
    let mut at = 0;
    let mut script = None;
    for l in lines {
        if l.note {
            spans.push(Span::new(at, at + l.text.len()).italic().color(p.muted));
        } else if script.is_none() {
            script = Some(at);
        }
        at += l.text.len() + 1;
    }
    if let Some(start) = script {
        spans.extend(syntax(&cx.t).spans(&Highlighter::builtin().highlight(Some("bash"), &all[start..]), start));
    }
    selectable(rich(all, spans).key("script").font(cx.t.font.t.mono_body).color(p.text).wrap_anywhere(), cx)
}

/// A question card's lines: the question in the text colour, options dim, a pick or a typed answer in the accent on
/// its tint, a picked option's preview dim under it.
fn ask(lines: &[AskLine], cx: &RowCtx) -> El {
    let p = cx.t.p;
    let all = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    let mut spans = Vec::new();
    let mut at = 0;
    for l in lines {
        let span = Span::new(at, at + l.text.len());
        spans.push(match (l.kind, l.chosen) {
            (AskKind::Question, _) => span.weight(MEDIUM).color(p.text),
            (AskKind::Option | AskKind::Typed, true) => span.color(p.accent).bg(p.ask_line(), cx.t.space.xxs),
            (AskKind::Outcome, true) => span.color(p.accent),
            _ => span.color(p.muted),
        });
        at += l.text.len() + 1;
    }
    selectable(rich(all, spans).key("question").font(cx.t.font.t.mono_body).color(p.muted).wrap_anywhere(), cx)
}
