//! Pieces every turn's builder shares: selectable body text and terminal output in its colours, the unselectable
//! labels round them, the ▸/▾ slot, a chip, a one-point rule, and a body that grows as the mode says: whole, clamped
//! to a few lines with a toggle, or in its fixed box that scrolls.

use crate::WindowShell;
use std::borrow::Cow;

use ccm_domain::ansi;
use ccm_domain::appearance::{Height, clamp_label, line_count};
use rune::{El, TextStyle, col, el, rich, row, text};

use super::ctx::RowCtx;
use crate::state::transcript::FoldKey;
use crate::tokens::ink::{Ground, Pair};
use crate::tokens::transcript::{fade_h, scroll_box};
use crate::tokens::{Tone, radii, size};
use crate::views::parts::{button, transcript_scrolling};

/// A tool or peer body's box keyed `key`: the tool body's fill and `px-3 py-2` padding; the caller rules its
/// left edge.
pub fn tool_box(key: &str, inner: El, cx: &RowCtx) -> El {
    col().key(key).w_full().px(cx.c.bubble_x).py(cx.c.bubble_y).radius(radii::CONTROL).fill(cx.t.p.tool_body).child(inner)
}

/// A body text the reader can select, wrapping anywhere, so a long path or token never widens its box.
pub fn says(s: impl Into<String>, font: TextStyle, cx: &RowCtx) -> El {
    selectable(text(s.into()).wrap_anywhere().font(font), cx)
}

/// A text or rich element the reader can select into the transcript's one selection.
pub fn selectable(e: El, cx: &RowCtx) -> El {
    e.selectable(true).selection_color(cx.t.p.text_selection)
}

/// Terminal output with its ANSI colours and styles over text in `tone`; the caller wraps or truncates it, and makes
/// a body of it `selectable`.
pub fn terminal(raw: &str, font: TextStyle, tone: Tone, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let base = p.tone(tone);
    let styled = ansi::parse(raw);
    let spans = styled.runs.iter().map(|r| p.term_span(r, base)).collect();
    let strikes: Vec<_> = styled.runs.iter().filter(|r| r.style.strike).map(|r| (r.start, r.end, None)).collect();
    rich(styled.text, spans).strikes(strikes).font(font).color(base)
}

/// A label round a body (a time, a model, a kind): never selected or copied.
pub fn label(s: impl Into<String>, key: &str, font: TextStyle) -> El {
    text(s.into()).key(key).font(font)
}

/// The turn's time in `font`, dim, and `⚑` after it while bookmarked.
pub fn time_and_flag(time: &str, font: TextStyle, bookmarked: bool, cx: &RowCtx) -> Vec<El> {
    let f = &cx.t.font.t;
    let mut out = vec![label(time, "time", font).color(cx.t.p.muted)];
    if bookmarked {
        out.push(label("⚑", "bookmark-flag", f.meta).label("Bookmarked").color(cx.t.p.accent));
    }
    out
}

/// The 14-point slot a disclosure row's ▸ or ▾ sits centred in, so labels after it line up; the glyph is in the row's
/// `text-sm`, so it shares the line of the text beside it.
pub fn chevron(open: bool, tone: Tone, cx: &RowCtx) -> El {
    let glyph = if open { "▾" } else { "▸" };
    row().key("chevron").w(cx.c.slot).justify_center().child(text(glyph).font(cx.t.font.t.bubble).color(cx.t.p.tone(tone)))
}

/// An empty slot as wide as the chevron's, for a row that does not open.
pub fn slot(cx: &RowCtx) -> El {
    el().w(cx.c.slot)
}

/// A bordered chip (`rounded border px-1.5 text-[11px] leading-4`) in `pair`'s colours.
pub fn chip(key: &str, says: impl Into<String>, pair: Pair, cx: &RowCtx) -> El {
    let t = text(says.into()).font(cx.t.font.t.chip).color(pair.ink).truncate();
    row().key(key).px(cx.c.chip_x).radius(radii::CONTROL).border(size::BORDER, pair.edge).shrink().child(t)
}

/// A one-point rule that takes the room left in its row; the caller fills it.
pub fn rule() -> El {
    el().grow(size::FILL).min_w(size::ZERO).h(size::BORDER)
}

/// How a body fits its turn under the mode.
pub struct Sized<'a> {
    pub key: &'a str,
    /// The lines the whole body runs to.
    pub lines: usize,
    pub height: Height,
    /// The fixed box `Height::Scroll` draws in, in the domain's logical pixels.
    pub scroll_px: u32,
    pub lifted: bool,
    /// The fold that lifts a clamp.
    pub lift: FoldKey,
    /// The fill the body's box draws on, which a clamp's fade ends in.
    pub ground: Ground,
    /// The body's line height, which the fade spans one and a half of.
    pub line_h: f32,
    /// The room under the body's box, kept outside a clamp so its fade ends at the box's edge.
    pub below: f32,
    /// The width of the rule the body's box draws at its left, which a clamp's fade starts past.
    pub rule: f32,
}

/// `body` (given how many lines it may show, `None` for all) in the mode's height: whole; at most a clamp's lines,
/// fading out over the cut, with `show all N lines` (or `show less` once lifted) under it; or in a box `scroll_px`
/// tall at most that scrolls inside.
pub fn sized(s: Sized<'_>, body: impl Fn(Option<usize>) -> El, cx: &RowCtx) -> El {
    match s.height {
        Height::Full => body(None).mb(s.below),
        Height::Clamp(n) => {
            if s.lines <= n as usize && !s.lifted {
                return body(None).mb(s.below);
            }
            let mut clamp = col().key(s.key).w_full().mb(s.below).child(body(if s.lifted { None } else { Some(n as usize) }));
            if !s.lifted && s.lines > n as usize {
                let (clear, fill) = cx.t.p.fade(s.ground);
                let fade = el().key("fade").pin(Some(s.rule), None, Some(size::ZERO), Some(size::ZERO)).h(fade_h(s.line_h));
                clamp = clamp.child(fade.gradient(clear, fill).radius(radii::CONTROL));
            }
            col().w_full().child(clamp).child(clamp_toggle(s.lines, n, s.lifted, s.lift, cx))
        }
        Height::Scroll => {
            let viewport = col().key(s.key).w_full().max_h(scroll_box(s.scroll_px)).child(body(None));
            let scrolling = transcript_scrolling(viewport, rune::ScrollSpec::default(), &cx.t);
            col().key(s.lift.frame()).w_full().mb(s.below).child(scrolling)
        }
    }
}

/// `show all N lines` under a clamped body, `show less` once lifted.
pub fn clamp_toggle(lines: usize, n: u32, lifted: bool, lift: FoldKey, cx: &RowCtx) -> El {
    let says = clamp_label(lines, n, lifted);
    let toggle = button(row().key("clamp").label(says.clone()).px(cx.t.space.xs).hover_fill(cx.t.p.hover).radius(radii::CONTROL))
        .on_press(move |st: &mut WindowShell| st.session_mut().toggle_lift(lift.clone()))
        .child(text(says).font(cx.t.font.caption).color(cx.t.p.muted));
    row().pt(cx.t.space.xxs).pb(cx.t.space.xs).child(toggle)
}

/// `text`'s first `limit` lines, or all of it.
pub fn cut(text: &str, limit: Option<usize>) -> Cow<'_, str> {
    match limit {
        Some(n) if line_count(text) > n => Cow::Owned(text.split('\n').take(n).collect::<Vec<_>>().join("\n")),
        _ => Cow::Borrowed(text),
    }
}
