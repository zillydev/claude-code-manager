//! A question card: Claude's `AskUserQuestion` part by part, Agy's `interaction_*` choice and its elicitation form
//! (`qN`, its `qN_other` the write-in), or OpenCode's form, or what Codex asked without waiting. The head is the part's header chip, `‹ n of N ›` when there are several, and
//! the question; the rows thumbnails of the images it names, its options (a circle, or a square to tick, a check once picked, each with its description),
//! then the own answer the box types; under them the highlighted option's preview.

use crate::WindowShell;
use std::rc::Rc;

use ccm_domain::backend::request::{Question, RequestCard};
use ccm_domain::machines::request::{CardKey, CardState};
use rune::{El, Icon, Span, col, el, rich, row, text};

use super::{number, option_row, words};
use crate::chat::card::{OWN_ROW, kept_row, row_hint, shown_answer};
use crate::state::chat::reveal::{CARD_OWN, card_option};
use crate::state::transcript::Thumb;
use crate::tokens::chat::CARD_ICON;
use crate::tokens::glyphs::chat::PEN_LINE_THIN;
use crate::tokens::glyphs::{CHECK, CHEVRON_LEFT, CHEVRON_RIGHT, CIRCLE, CLOSE, SQUARE};
use crate::tokens::transcript::{INLINE_THUMB_MAX_H, LEFT_RULE};
use crate::tokens::typography::MEDIUM;
use crate::tokens::{Theme, opacity, radii, size};
use crate::views::parts::glyph;
use crate::views::transcript::cards::images::picture;
use crate::views::transcript::cards::preview;
use crate::views::transcript::ctx::RowCtx;

/// The card's head and its rows, for the part on screen. `asks` heads a question Codex does not wait on, which ✕ closes.
pub(super) fn parts(
    card: &RequestCard,
    s: &CardState,
    questions: &[Question],
    asks: Option<&str>,
    thumbs: &dyn Fn(&Question) -> Vec<Thumb>,
    t: &Theme,
    cx: &dyn Fn() -> Rc<RowCtx>,
) -> (El, Vec<El>) {
    let Some(q) = questions.get(s.part) else { return (el(), Vec::new()) };
    let p = t.p;
    let mut top = row().key("card-top").w_full().pb(t.space.xs).gap(t.space.sm).center_y();
    if let Some(header) = &q.header {
        let chip = text(header.clone()).key("card-header").px(t.chip_pad()).py(crate::tokens::chat::CHIP_PY);
        top = top.child(chip.radius(radii::CONTROL).border(size::BORDER, p.border).font(t.font.t.meta).color(p.muted));
    }
    top = top.children(asks.map(|says| text(says.to_owned()).key("card-asks").font(t.font.t.meta).color(p.muted)));
    if questions.len() > 1 || asks.is_some() {
        top = top.child(el().grow(size::FILL));
    }
    if questions.len() > 1 {
        top = top.child(pager(s.part, questions.len(), t));
    }
    top = top.children(asks.map(|_| close(t)));
    let says = text(q.text.clone()).key("card-question").w_full().pb(t.space.sm).wrap_anywhere();
    let says = says.font(t.font.dialog_title.lh(t.font.t.bubble.line_height)).color(p.text);
    let head = col().key("card-head").w_full().child(top).child(says);
    let ticks = s.picks.get(s.part).map(Vec::as_slice).unwrap_or_default();
    let options = q.options.iter().enumerate().map(|(i, o)| option(card, s, q, i, ticks.contains(&i), o, t));
    let mut rows: Vec<El> = Some(thumbs(q)).filter(|list| !list.is_empty()).map(|list| images(&list, &cx(), t)).into_iter().collect();
    rows.push(super::options(options.chain(q.other.as_ref().map(|_| own(card, s, q, t))), t));
    let shown = q.options.get(s.highlight).and_then(|o| o.preview.as_deref());
    rows.extend(shown.map(|md| shown_preview(md, &cx(), t)));
    (head, rows)
}

/// `‹ 2 of 3 ›`: the arrows step as ← and → do, each dimmed at its end.
fn pager(part: usize, of: usize, t: &Theme) -> El {
    let step = |key: &str, tip: &str, icon: &'static Icon, by: CardKey, off: bool| {
        let b = tool(key, tip, icon, t);
        if off {
            b.opacity(opacity::DISABLED).disabled(true)
        } else {
            b.hover_fill(t.p.hover).on_press(move |s: &mut WindowShell| {
                let s = s.session_mut();
                s.card_key(by, false);
            })
        }
    };
    row()
        .key("card-pager")
        .gap(t.space.xxs)
        .center_y()
        .child(step("card-previous", "Previous question (←)", &CHEVRON_LEFT, CardKey::Left, part == 0))
        .child(text(format!("{} of {of}", part + 1)).font(t.font.t.tabular).color(t.p.muted))
        .child(step("card-next", "Next question (→)", &CHEVRON_RIGHT, CardKey::Right, part + 1 == of))
}

/// ✕: the question on screen goes unanswered.
fn close(t: &Theme) -> El {
    let b = tool("card-close", "Close without answering", &CLOSE, t).hover_fill(t.p.hover);
    b.on_press(|s: &mut WindowShell| s.session_mut().dismiss_ask())
}

/// A small icon button at the head's right end.
fn tool(key: &str, tip: &str, icon: &'static Icon, t: &Theme) -> El {
    let b = row().key(key).role("button").label(tip).help(tip).h(size::MORE).px(t.space.xxs).center().radius(radii::CONTROL);
    b.preserve_focus_on_press(true).child(glyph(icon, CARD_ICON).color(t.p.muted))
}

fn option(
    card: &RequestCard,
    s: &CardState,
    q: &Question,
    i: usize,
    picked: bool,
    o: &ccm_domain::backend::request::QuestionOption,
    t: &Theme,
) -> El {
    let p = t.p;
    let icon = match (picked, q.multi_select) {
        (true, _) => &CHECK,
        (false, true) => &SQUARE,
        (false, false) => &CIRCLE,
    };
    let mark = glyph(icon, CARD_ICON).key("card-mark").self_start().mt(t.card_icon_drop()).color(if picked { p.accent } else { p.muted });
    let weight = if picked { vec![Span::new(0, o.label.len()).weight(MEDIUM)] } else { Vec::new() };
    let label = rich(o.label.clone(), weight).key("label").w_full().wrap_anywhere().font(t.font.t.bubble).color(p.text);
    let about = o.description.as_ref().map(|d| text(d.clone()).key("about").w_full().wrap_anywhere().font(t.font.t.meta).color(p.muted));
    option_row(card_option(i), s.highlight == i, row_hint(card, s, i), Some(i), t)
        .child(number(Some(i + 1), t))
        .child(mark)
        .child(words(label, about))
}

/// The own answer: what Enter with text in the box gives the part, or the answer kept for it as the card moved on.
fn own(card: &RequestCard, s: &CardState, q: &Question, t: &Theme) -> El {
    let p = t.p;
    let n = q.options.len();
    let mark = glyph(&PEN_LINE_THIN, CARD_ICON).key("card-mark").self_start().mt(t.card_icon_drop()).color(p.muted);
    let kept = s.typed.get(s.part).and_then(Option::as_deref);
    let (says, press) = match kept {
        Some(kept) => {
            let shown = shown_answer(q, kept);
            let all = kept_row(shown);
            let at = all.len() - shown.len();
            let words = rich(all.clone(), vec![Span::new(at, all.len()).color(p.text)]);
            (words, Some(n))
        }
        None => (text(OWN_ROW), None),
    };
    let says = says.key("label").w_full().wrap_anywhere().font(t.font.t.bubble).color(p.muted);
    option_row(CARD_OWN.into(), s.highlight == n, row_hint(card, s, n), press, t)
        .child(number(None, t))
        .child(mark)
        .child(words(says, None))
}

/// The images the question names, side by side over its options; a press opens one in the lightbox. No Tab stop, so
/// Shift+Tab from the box still lands on the card.
fn images(thumbs: &[Thumb], cx: &RowCtx, t: &Theme) -> El {
    let drawn = thumbs
        .iter()
        .enumerate()
        .map(|(i, thumb)| picture(thumb, format!("image-{i}"), format!("Image {}", i + 1), INLINE_THUMB_MAX_H, cx).focusable(false));
    row().key("question-images").w_full().flex_wrap().items_start().gap(t.space.sm).pb(t.space.sm).children(drawn)
}

/// The highlighted option's preview, ruled at its left on the tool body's fill, as tall as it is: the card's rows
/// scroll it, so it never holds a scroller inside theirs.
fn shown_preview(md: &str, cx: &RowCtx, t: &Theme) -> El {
    col()
        .key("card-preview")
        .w_full()
        .mt(t.space.sm)
        .px(t.space.md)
        .py(t.space.sm)
        .radius(radii::CONTROL)
        .fill(t.p.tool_body)
        .border_sides(LEFT_RULE, t.p.border)
        .child(preview(md, cx))
}
