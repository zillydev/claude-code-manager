//! The waiting card over the queue tray, a question's or a permission's: on the surface, its border in the accent while
//! Shift+Tab gives it the keys, its head and its keys line fixed and its rows scrolling between them, dimmed while its
//! answer is on its way. A press on a row acts as its key would and leaves the keyboard where it was; the lock's dwell
//! and single flight are the state's (`state::chat::cards`).

mod permission;
mod question;

use crate::WindowShell;
use std::rc::Rc;

use ccm_domain::backend::request::{RequestBody, RequestSource};
use ccm_domain::machines::queue::ComposerTurn;
use ccm_domain::machines::request::ask_line;
use rune::{El, KeyEvent, Tx, col, row, text};

use super::laid;
use crate::chat::card::keys_line;
use crate::state::State;
use crate::state::chat::reveal::card_option;
use crate::state::chat::{CARD, DockPart};
use crate::tokens::{Theme, opacity, radii, size};
use crate::views::parts::hard_scrolling;
use crate::views::transcript::ctx::RowCtx;

/// The shown session's waiting card; `max_h`: half the pane below the header, once laid out.
/// `max_h` caps the card; `room` (what the dock leaves it beside the activity row and a one-line box) caps its floor
/// too, so the box stays on screen.
pub(super) fn card(root: &crate::WindowShell, max_h: Option<f32>, room: Option<f32>, raised: bool, t: &Theme) -> Option<El> {
    let s = root.session();
    let chat = s.chat()?;
    let (card, state) = chat.card()?;
    let p = t.p;
    let asks = (card.source == RequestSource::CodexAsk).then(|| ask_line(card, chat.composer_turn() == ComposerTurn::Foreground));
    let (head, rows) = match &card.body {
        RequestBody::Questions { questions } => {
            question::parts(card, state, questions, asks.as_deref(), &|q| s.question_thumbs(q), t, &|| row_ctx(s, t))
        }
        RequestBody::Permission(perm) => permission::parts(root, card, state, perm, t),
    };
    let keys = keys_line(card, state, &s.chat.draft.text, s.chat.card_focused);
    // Keyed by whether an answer goes through yet (the arrival dwell), so a script can wait to answer.
    let keys_key = if state.ready(s.now_at()) { "card-keys-armed" } else { "card-keys" };
    let middle = col().key("card-rows").w_full().children(rows).on_layout_tx(laid(DockPart::Rows));
    let middle = if state.sending { middle.opacity(opacity::DISABLED_SOFT) } else { middle };
    let frame = col()
        .key(CARD)
        .role("group")
        .label(asks.unwrap_or_else(|| "Waiting for your answer".to_owned()))
        .w_full()
        .px(t.space.md)
        .py(t.pill_pad())
        .radius(radii::CARD)
        .fill(if raised { p.inset } else { p.surface })
        .border(size::BORDER, p.border)
        .focusable(true)
        .no_focus_ring()
        .focus_border(p.accent)
        .preserve_focus_on_press(true)
        .on_focus_change(|s: &mut WindowShell, focused: bool, _tx: &mut Tx| s.session_mut().card_focus_moved(focused))
        .on_key(|s: &mut WindowShell, ev: &KeyEvent, tx: &mut Tx| s.session_mut().card_press(ev, false, tx))
        // In a short pane the card gives up rows down to its first option before the box under it leaves the window.
        .shrink()
        .min_h([max_h, room].into_iter().flatten().fold(s.card_floor(), |floor, cap| floor.min(cap)))
        .on_layout_tx(laid(DockPart::Frame))
        .child(head)
        .child(hard_scrolling(middle, t).w_full().shrink().min_h(size::ZERO).on_layout_tx(laid(DockPart::Scroller)))
        .child(text(keys).key(keys_key).w_full().pt(t.space.sm).wrap_anywhere().font(t.font.t.meta).color(p.muted));
    Some(match max_h {
        Some(h) => frame.max_h(h),
        None => frame,
    })
}

/// The context the transcript's builders draw a body with, for a permission's input and an option's preview.
fn row_ctx(s: &State, t: &Theme) -> Rc<RowCtx> {
    Rc::new(RowCtx::new(t, s.mode(), None, s.transcript_view().tables(), s.shown_models()))
}

/// A row the card's keys choose and, with `press`, a press too: the highlighted one on the hover fill inside a hairline
/// in the accent, a pressable one filled under the pointer; its texts share their first baseline.
fn option_row(key: String, active: bool, hint: &str, press: Option<usize>, t: &Theme) -> El {
    let key_is_first = key == card_option(0);
    let r = row()
        .key(key)
        .role("option")
        .label(hint.to_owned())
        .checked(active)
        .w_full()
        .items_baseline()
        .gap(t.space.sm)
        .px(t.space.sm)
        .py(t.space.xs)
        .radius(radii::CONTROL)
        .preserve_focus_on_press(true);
    let r = if key_is_first { r.on_layout_tx(laid(DockPart::First)) } else { r };
    let r = match press {
        Some(at) => r.on_press(move |s: &mut WindowShell| {
            let s = s.session_mut();
            s.card_click(at);
        }),
        None => r,
    };
    match (active, press) {
        (true, _) => r.fill(t.p.hover).border(size::BORDER, t.p.accent),
        (false, Some(_)) => r.hover_fill(t.p.hover),
        (false, None) => r,
    }
}

/// A row's texts after its number and mark: the room left in the row, never its texts' one-line width, so a long
/// description wraps inside the row rather than running past it.
fn words(label: El, under: Option<El>) -> El {
    col().key("words").grow(size::FILL).shrink().min_w(size::ZERO).child(label).children(under)
}

/// The rows the card's keys step through (`flex-col gap-1`).
fn options(rows: impl Iterator<Item = El>, t: &Theme) -> El {
    col().key("card-options").w_full().gap(t.space.xs).children(rows)
}

/// A row's number (`w-4 text-right tabular-nums`), on its label's baseline; an empty cell as wide when `n` is none.
fn number(n: Option<usize>, t: &Theme) -> El {
    let f = &t.font.t;
    let cell = row().key("n").w(t.space.lg).justify_end();
    match n {
        Some(n) => cell.child(text(n.to_string()).key("number").font(f.tabular).color(t.p.muted)),
        None => cell,
    }
}
