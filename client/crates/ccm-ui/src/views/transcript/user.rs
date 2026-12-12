//! The reader's side of the page, at the right: a prompt's bubble, a slash command with what it printed under `⎿` at
//! the left, and a `!` shell command's box with its stdout and stderr. A bubble shrinks to its text and wraps at three
//! quarters of the column.

use ccm_domain::ansi;
use ccm_domain::appearance::{SCROLL_PX, line_count};
use rune::{El, col, row};

use super::actions::{Hang, slot};
use super::body::{Sized, cut, label, says, selectable, sized, terminal, time_and_flag};
use super::cards::images::strip;
use super::ctx::RowCtx;
use super::embed::Embed;
use super::marks::paint;
use super::prose::markdown;
use crate::state::transcript::{FoldKey, Found, Part, Row, TurnRow};
use crate::tokens::glyphs::OUTCOME;
use crate::tokens::ink::Ground;
use crate::tokens::transcript::{BUBBLE_MAX, THUMB_MAX_H, TOP_RULE};
use crate::tokens::{Tone, radii, size};
use crate::transcript::command_output;
use crate::transcript::find::{Field, SegId};
use crate::views::parts::glyph;

/// A prompt: its time (and the hover actions `embed` gives) over a bubble of its plain text, its images under it. Blank
/// text draws no bubble, and its images take the bubble's place under the head.
pub fn prompt(row_: &Row, tr: &TurnRow, text_: &str, cx: &RowCtx, embed: &dyn Embed) -> El {
    let f = &cx.t.font.t;
    let thumbs: Vec<_> = tr.thumbs(None).collect();
    let images = strip(&thumbs, 0, "images", THUMB_MAX_H, cx);
    let side = col().key("side").w_frac(BUBBLE_MAX).items_end();
    let side = if text_.trim().is_empty() {
        side.children(images.map(|s| s.pt(size::ZERO)))
    } else {
        let found = tr.found(SegId::new(None, Field::User));
        let bubble = bubble(cx).child(paint(says(text_, f.bubble, cx).key("text").color(cx.t.p.text), found, 0, cx));
        side.child(bubble).children(images)
    };
    let actions = slot(embed.actions(row_, cx), Hang::Left, cx);
    col().w_full().items_end().child(head(tr, Some(actions), None, cx)).child(side)
}

/// A slash command at the right (`› /cmd`), and what it printed under `⎿` at the left: terminal output in the shell
/// output's box, anything else as dim Markdown; `/clear`'s nothing and `/compact`'s `Compacted` draw nothing.
pub fn command(row_: &Row, tr: &TurnRow, command: &str, output: Option<&str>, cx: &RowCtx) -> El {
    let f = &cx.t.font.t;
    let line = row()
        .key("command")
        .w_full()
        .gap(cx.c.head_gap)
        .justify_end()
        .center_y()
        .children(time_and_flag(&tr.time, cx.t.font.t.meta, tr.bookmarked, cx))
        .child(label("›", "prompt-mark", f.glyph_line).color(cx.t.p.accent))
        .child(paint(says(command, f.mono_item_strong, cx).key("text").color(cx.t.p.accent).shrink(), said(tr), 0, cx));
    let Some(out) = command_output(command, output) else { return col().w_full().child(line) };
    let found = tr.found(SegId::new(None, Field::Output));
    let body = if ansi::has_escapes(out) {
        let lift = FoldKey::new(&row_.id, None, Part::Body);
        let pre =
            |limit| selectable(paint(terminal(&cut(out, limit), f.mono_body, Tone::Muted, cx).wrap_anywhere(), found, 0, cx), cx).w_full();
        let s = Sized {
            key: "output",
            lines: line_count(out),
            height: cx.mode.shell_output,
            scroll_px: SCROLL_PX.shell_output,
            lifted: tr.is_lifted(None, Part::Body),
            lift,
            ground: Ground::Bg,
            line_h: f.mono_body.line_height,
            below: size::ZERO,
            rule: size::ZERO,
        };
        sized(s, pre, cx)
    } else {
        markdown("output", out, &cx.md.muted, cx.c.outcome_inset(), found, cx)
    };
    col().w_full().child(line).child(outcome(body, cx).pt(cx.c.head))
}

/// A `!` command at the right: `shell` over a box with `$ command` and its output, stdout dim and stderr red.
pub fn bash(row_: &Row, tr: &TurnRow, command: &str, stdout: Option<&str>, stderr: Option<&str>, cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    let mut boxed = bubble(cx);
    let ran = !command.trim().is_empty();
    if ran {
        let line = row()
            .key("command")
            .gap(cx.c.head_gap)
            .center_y()
            .child(label("$", "dollar", f.mono_item_strong).color(p.tool))
            .child(paint(says(command, f.mono_item_strong, cx).key("text").color(p.tool).shrink(), said(tr), 0, cx));
        boxed = boxed.child(line);
    }
    let drawn = |s: &&str| !ansi::strip(s).is_empty();
    let (out, err) = (stdout.filter(drawn), stderr.filter(drawn));
    if out.is_some() || err.is_some() {
        let text_ = [out, err].into_iter().flatten().collect::<Vec<_>>().join("\n");
        let lift = FoldKey::new(&row_.id, None, Part::Body);
        let streams = |limit| {
            let shown = cut(&text_, limit);
            // A clamp cuts the joined text; stdout keeps the lines it had, stderr the rest.
            let out_lines = out.map_or(0, |o| o.split('\n').count());
            let mut lines = shown.split('\n');
            let head: Vec<&str> = lines.by_ref().take(out_lines).collect();
            let tail: Vec<&str> = lines.collect();
            let mut c = col().key("streams").w_full().items_start();
            if !head.is_empty() {
                c = c.child(stream(&head.join("\n"), "stdout", Tone::Muted, cx));
            }
            if !tail.is_empty() {
                c = c.child(stream(&tail.join("\n"), "stderr", Tone::Danger, cx));
            }
            c
        };
        let s = Sized {
            key: "output",
            lines: line_count(&text_),
            height: cx.mode.shell_output,
            scroll_px: SCROLL_PX.shell_output,
            lifted: tr.is_lifted(None, Part::Body),
            lift,
            ground: Ground::Surface,
            line_h: f.mono_body.line_height,
            below: size::ZERO,
            rule: size::ZERO,
        };
        let output = sized(s, streams, cx);
        boxed = if ran {
            boxed.child(col().w_full().mt(cx.c.output_gap).pt(cx.c.output_gap).border_sides(TOP_RULE, p.border).child(output))
        } else {
            boxed.child(output)
        };
    }
    let shell = label("shell", "shell", f.meta_strong).color(p.tool);
    col().w_full().items_end().child(head(tr, None, Some(shell), cx)).child(col().key("side").w_frac(BUBBLE_MAX).items_end().child(boxed))
}

/// Find's matches in a command's own text.
fn said(tr: &TurnRow) -> Option<&Found> {
    tr.found(SegId::new(None, Field::Command))
}

/// One of a `!` command's output streams, its ANSI colours over `tone`.
fn stream(raw: &str, key: &str, tone: Tone, cx: &RowCtx) -> El {
    selectable(terminal(raw, cx.t.font.t.mono_body, tone, cx).key(key).wrap_anywhere(), cx)
}

/// The bordered surface a prompt or a `!` command sits in, as wide as its text up to the side's width.
pub(super) fn bubble(cx: &RowCtx) -> El {
    let p = cx.t.p;
    col().key("bubble").shrink().radius(radii::CARD).border(size::BORDER, p.border).fill(p.surface).px(cx.c.bubble_x).py(cx.c.bubble_y)
}

/// A right-side turn's head: its hover actions, its time (and `⚑`), then what it is.
fn head(tr: &TurnRow, actions: Option<El>, what: Option<El>, cx: &RowCtx) -> El {
    row()
        .key("head")
        .w_full()
        .gap(cx.c.head_gap)
        .justify_end()
        .center_y()
        .pb(cx.c.head)
        .children(actions)
        .children(time_and_flag(&tr.time, cx.t.font.t.meta, tr.bookmarked, cx))
        .children(what)
}

/// What a local command printed while the file does not hold it yet, as its settled turn draws it: dim Markdown.
pub fn printed(out: &str, cx: &RowCtx) -> El {
    markdown("output", out, &cx.md.muted, cx.c.outcome_inset(), None, cx)
}

/// What a command printed, or how a turn ended, under the reply's indent: `⎿` in its gutter, then `body`.
pub fn outcome(body: El, cx: &RowCtx) -> El {
    let mark = row().key("outcome-mark").w(cx.c.gutter).child(glyph(&OUTCOME, cx.t.font.t.bubble.line_height).color(cx.t.p.muted));
    row().key("outcome").w_full().pl(cx.c.indent).child(mark).child(col().grow(size::FILL).min_w(size::ZERO).child(body))
}
