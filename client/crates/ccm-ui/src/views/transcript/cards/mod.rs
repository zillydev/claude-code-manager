//! A tool call in a reply: its header line, and once any part is open, under the card's indent, each part's body or,
//! for a part the mode keeps closed, a row saying what it holds (`input · 12 lines`). A press on the header opens every
//! part, or closes them all; a part's row opens that part. An answered question draws as the user's answer instead.
//!
//! Diffs draw through `Embed`, which builds a `DiffView` over the state that holds it; the rest is a pure function of
//! the row and its context.

mod ask;
pub(super) mod diff;
mod header;
pub mod images;
mod input;
mod output;

use crate::WindowShell;
use std::borrow::Cow;

use ccm_domain::appearance::{Height, SCROLL_PX};
use rune::{El, col, row, text};

use super::ctx::RowCtx;
use super::embed::Embed;
use crate::state::transcript::{FoldKey, Part, Row, TurnRow};
use crate::tokens::radii;
use crate::transcript::cards::{Card, Field, files_label};
use crate::transcript::find::{self, SegId};
use crate::views::parts::button;

/// The card for the call in block `at` of `row`.
pub fn call(row_: &Row, tr: &TurnRow, at: usize, card: &Card, cx: &RowCtx, embed: &dyn Embed) -> El {
    if let Some(answer) = &card.answer {
        return ask::answer(answer, tr.found(SegId::new(Some(at), find::Field::Card(Field::Answer))), tr.shots(at), cx);
    }
    let parts: Vec<Part> = [Part::Input, Part::Output].into_iter().chain(card.changes.as_ref().map(|_| Part::Changes)).collect();
    let is_open = |p: Part| tr.is_open(Some(at), p);
    let open = parts.iter().any(|p| is_open(*p));
    let keys: Vec<FoldKey> = parts.iter().map(|p| FoldKey::new(&row_.id, Some(at), *p)).collect();
    let found = |f: Field| tr.found(SegId::new(Some(at), find::Field::Card(f)));
    let head = header::line(card, open, keys, [found(Field::Name), found(Field::Summary)], cx);
    if !open {
        return col().key("card").w_full().child(head);
    }
    let part = CardParts { row: row_, tr, at, cx };
    let mut body = col().key("parts").w_full().pl(cx.c.indent);
    body = body.child(if is_open(Part::Input) {
        input::body(&card.input, card.input_lines, part.sizing(Part::Input, card), embed, found(Field::Input), cx)
    } else {
        part.row(Part::Input, format!("input · {}", lines_label(card.input_lines)))
    });
    body = body.child(match (&card.output, is_open(Part::Output)) {
        (Some(out), true) => {
            let thumbs = tr.thumbs(Some(at)).collect();
            output::body(out, card.output_lines, thumbs, part.sizing(Part::Output, card), found(Field::Result), cx)
        }
        (Some(_), false) => part.row(Part::Output, format!("output · {}", lines_label(card.output_lines))),
        // A live call is still running: where its result will go stays empty.
        (None, _) if tr.pending => col(),
        (None, true) => output::none(cx),
        (None, false) => part.row(Part::Output, "output · no result".to_owned()),
    });
    if let Some(ch) = &card.changes {
        body = body.child(if is_open(Part::Changes) {
            diff::changes(ch, part.sizing(Part::Changes, card), embed, found(Field::Changes), cx)
        } else {
            part.row(Part::Changes, format!("changes · {}", files_label(ch.count())))
        });
    }
    col().key("card").w_full().child(head).child(body)
}

/// The turn key a waiting card's bodies draw under: no row of the transcript has it.
const REQUEST: &str = "request";

/// A call's input body, as a waiting permission shows what it would run (`ToolInput` over the box): in its own box
/// `SCROLL_PX.tool_input` tall at most, so a long command never makes the card (and its floor) taller than that.
pub fn whole_input(card: &Card, embed: &dyn Embed, cx: &RowCtx) -> El {
    let lift = FoldKey::new(REQUEST, None, Part::Input);
    let sizing = Sizing { height: Height::Scroll, scroll_px: SCROLL_PX.tool_input, lifted: true, lift, row_key: REQUEST.into(), block: 0 };
    input::body(&card.input, card.input_lines, sizing, embed, None, cx)
}

/// A question option's preview, its code unboxed. One with no code fence is a mockup laid out in columns, so it draws
/// as code: Markdown would strip its indents and set it in the UI font.
pub fn preview(md: &str, cx: &RowCtx) -> El {
    let fenced = md.lines().map(str::trim_start).any(|l| l.starts_with("```") || l.starts_with("~~~"));
    let src = if fenced { Cow::Borrowed(md) } else { Cow::Owned(format!("```\n{md}\n```")) };
    super::prose::plain("preview", &src, &cx.md.preview, cx.c.card_inset(), None, cx)
}

/// `1 line`, `12 lines`.
fn lines_label(n: usize) -> String {
    format!("{n} line{}", if n == 1 { "" } else { "s" })
}

/// How a part's body fits the mode: its height knob, its fixed box, and whether the reader lifted its clamp.
pub struct Sizing {
    pub height: ccm_domain::appearance::Height,
    pub scroll_px: u32,
    pub lifted: bool,
    pub lift: FoldKey,
    /// The element key a diff draws under, unique in the window.
    pub row_key: String,
    pub block: usize,
}

/// One card's parts, for their rows and sizes.
struct CardParts<'a> {
    row: &'a Row,
    tr: &'a TurnRow,
    at: usize,
    cx: &'a RowCtx,
}

impl CardParts<'_> {
    fn sizing(&self, part: Part, card: &Card) -> Sizing {
        let m = self.cx.mode;
        let (height, scroll_px) = match part {
            Part::Input if card.is_diff() => (m.diffs.height, SCROLL_PX.diffs),
            Part::Input => (m.tool_input.height, SCROLL_PX.tool_input),
            Part::Changes => (m.diffs.height, SCROLL_PX.diffs),
            _ => (m.tool_output.height, SCROLL_PX.tool_output),
        };
        Sizing {
            height,
            scroll_px,
            lifted: self.tr.is_lifted(Some(self.at), part),
            lift: FoldKey::new(&self.row.id, Some(self.at), part),
            row_key: self.row.key.clone(),
            block: self.at,
        }
    }

    /// A closed part of an open card: `▸ input · 12 lines`, opening it on a press.
    fn row(&self, part: Part, says: String) -> El {
        let (cx, p) = (self.cx, self.cx.t.p);
        let key = FoldKey::new(&self.row.id, Some(self.at), part);
        let name = match part {
            Part::Input => "input-row",
            Part::Changes => "changes-row",
            _ => "output-row",
        };
        button(row().key(name).label(format!("Show the {says}")).w_full().px(cx.c.row_x).py(cx.t.space.xxs).radius(radii::CONTROL))
            .hover_fill(p.hover)
            .mb(cx.t.space.xs)
            .on_press(move |s: &mut WindowShell| s.session_mut().set_fold(key.clone(), true))
            .child(row().key("chevron").w(cx.c.slot).justify_center().child(text("▸").font(cx.t.font.t.meta).color(p.muted)))
            .child(text(says).font(cx.t.font.t.meta).color(p.muted))
    }
}
