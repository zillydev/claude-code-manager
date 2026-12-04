//! Diffs in cards, through rune-kit's `DiffView`: an edit's input, and each file a shell command changed under its
//! card's changes part (`FileChanges.tsx`). `DiffView` scrolls itself, so its box is always a definite height: its
//! rows' whole height, capped by the mode (the 300-point box, a clamp's lines, or none), never auto-height. Its file
//! header carries the Tauri heading (`Updated path +1 −1`), where find's matches paint; line numbers are its own.
//! `DiffView` paints no ranges in its lines, so find marks the active match's line by selecting it (the window's
//! state does) and scrolls it to the middle.

use ccm_domain::appearance::Height;
use rune::{El, Span, col, el, rich, row, text};

use super::super::body::clamp_toggle;
use super::super::ctx::RowCtx;
use super::super::embed::Embed;
use super::super::marks::paint_part;
use super::Sizing;
use crate::state::transcript::{Found, changes_key, diff_key};
use crate::tokens::ink::Ground;
use crate::tokens::transcript::{LEFT_RULE, RULE_W, diff_h, fade_h, scroll_box};
use crate::tokens::typography::MEDIUM;
use crate::tokens::{Theme, radii, size};
use crate::transcript::cards::{Changes, DiffFile, DiffRow, Heading, Hunks, Placed};

/// An edit's diff in its ruled box (its heading alone when nothing changed).
pub fn edit(d: &DiffFile, s: Sizing, embed: &dyn Embed, found: Option<&Found>, cx: &RowCtx) -> El {
    let head = marked(&d.heading(), 0, &d.placed().1, found, cx);
    let el = match d.hunks.lines.is_empty() {
        true => head.key("heading-only"),
        false => boxed(&diff_key(&s.row_key, s.block), &d.hunks, head, &s, embed, cx),
    };
    el.mb(cx.t.space.xs)
}

/// A shell command's changes: each file's diff (a file the patch holds no lines of is its heading alone), then the
/// files Claude Code left out.
pub fn changes(ch: &Changes, s: Sizing, embed: &dyn Embed, found: Option<&Found>, cx: &RowCtx) -> El {
    let rows = ch.placed().1;
    let mut c = col().key("changes").w_full().pt(cx.t.space.xs).gap(cx.t.space.xs);
    for (i, f) in ch.files.iter().enumerate() {
        let head = marked(&f.heading(), i, &rows, found, cx);
        c = c.child(if f.hunks.lines.is_empty() {
            head.key(format!("file-{i}"))
        } else {
            boxed(&changes_key(&s.row_key, s.block, i), &f.hunks, head, &s, embed, cx)
        });
    }
    if let Some(more) = ch.more_text() {
        c = c.child(text(more).key("more").font(cx.t.font.t.meta.italic()).color(cx.t.p.muted).px(cx.t.space.xs));
    }
    c.mb(cx.t.space.xs)
}

/// The diff keyed `key` in a box as tall as the mode lets it, ruled in the tool colour; clamped, it fades over its cut
/// with the toggle under it. The box holds the view's rows exactly: its header, a code line per line and a folded row
/// per gap (a clamp counts lines, the gaps before them included).
fn boxed(key: &str, hunks: &Hunks, head: El, s: &Sizing, embed: &dyn Embed, cx: &RowCtx) -> El {
    let lh = cx.t.font.t.mono_body.line_height;
    let lines = hunks.lines.len();
    let whole = diff_h(1, lines, hunks.gaps.len(), lh);
    let upto = |n: usize| diff_h(1, n, hunks.gaps.iter().filter(|g| g.at < n).count(), lh);
    let (h, clamped) = match s.height {
        Height::Full => (whole, None),
        Height::Scroll => (whole.min(scroll_box(s.scroll_px)), None),
        Height::Clamp(n) if s.lifted || lines <= n as usize => (whole, (s.lifted && lines > n as usize).then_some(n)),
        Height::Clamp(n) => (upto(n as usize), Some(n)),
    };
    let mut frame = col()
        .key(format!("{key}-box"))
        .w_full()
        .h(h)
        .radius(radii::CONTROL)
        .clip_rounded(radii::CONTROL)
        .border_sides(LEFT_RULE, cx.t.p.tool)
        // The view fills what it is given, so it starts past the rule rather than painting over it.
        .pl(RULE_W)
        .child(embed.diff(key, head, cx));
    if clamped.is_some() && !s.lifted {
        let (clear, fill) = cx.t.p.fade(Ground::ToolBody);
        let fade = el().key("fade").pin(Some(RULE_W), None, Some(size::ZERO), Some(size::ZERO)).h(fade_h(lh));
        frame = frame.child(fade.gradient(clear, fill));
    }
    match clamped {
        Some(n) => col().w_full().child(frame).child(clamp_toggle(lines, n, s.lifted, s.lift.clone(), cx)),
        None => frame,
    }
}

/// File `file`'s heading with the matches find found in it, `rows` placing it in the part's find text.
fn marked(h: &Heading, file: usize, rows: &[Placed], found: Option<&Found>, cx: &RowCtx) -> El {
    let el = heading(h, &cx.t);
    match rows.iter().find(|p| p.file == file && p.row == DiffRow::Heading) {
        Some(p) => paint_part(el, found, p.range.clone(), cx),
        None => el,
    }
}

/// `Updated /repo/a.md +1 −1` (the verb in the text colour, the counts in theirs), or for an edit its path and counts.
fn heading(h: &Heading, t: &Theme) -> El {
    let p = t.p;
    let (says, runs) = h.text();
    let mut spans: Vec<Span> = runs.verb.map(|v| Span::new(v.start, v.end).weight(MEDIUM).color(p.text)).into_iter().collect();
    spans.push(Span::new(runs.added.start, runs.added.end).color(p.assistant));
    spans.extend(runs.removed.map(|r| Span::new(r.start, r.end).color(p.danger)));
    let line = rich(says, spans).key("heading").font(t.font.t.meta).color(p.muted).truncate_head().min_w(size::ZERO);
    row().w_full().px(t.chat().row_x).center_y().child(line)
}
