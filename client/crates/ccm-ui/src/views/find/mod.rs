//! The Find tab (⌘3, ⇧⌘F): the query field, its box in the accent while focused, with its ✕ (clearing the query, its
//! hits and any search in flight), the operator legend while the field has focus between words and no query has run,
//! the pills saying how the query parses, a refused query's errors, then under a hairline the count, the hits under their
//! sessions' headers, and Load more while the backend holds more. Return runs the query; the popup at the caret draws
//! in the overlay layer (`popup`).

pub(super) use popup::month;

mod popup;
mod results;

use crate::WindowShell;
use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{El, Tx, col, row, text};

use super::parts::{boxed, button, field_clear, field_line, hairline, input};
use crate::search::complete::{Popup, operators_offered};
use crate::search::pills::pills;
use crate::state::State;
use crate::state::find::on_find_key;
use crate::tokens::{Theme, Tone, radii, size};

pub(super) use popup::popup;

/// The Find tab's query field.
pub const FIND_FIELD: &str = "find-field";

pub(super) fn pane(s: &State, t: &Theme) -> El {
    let field = input(&s.find.query, t.font.control, FIND_FIELD, "Find in every session", "Search all sessions…", t)
        .single_line()
        .grow(size::FILL)
        .min_w(size::ZERO)
        .on_edit(|s: &mut WindowShell| &mut s.session_mut().find.query)
        .on_input_change(|s: &mut WindowShell, _tx: &mut Tx| s.session_mut().find_edited())
        .on_input_key(|w: &mut WindowShell, ev, tx| on_find_key(w.session_mut(), ev, tx))
        .on_submit(|s: &mut WindowShell, _tx: &mut Tx| s.session_mut().submit_find())
        .on_focus_change(|s: &mut WindowShell, focused: bool, _tx: &mut Tx| {
            let s = s.session_mut();
            s.focus_moved(KeyFocus::Other, focused);
            s.find_focus(focused);
        });
    let mut boxed_field = field_line("find-box", field, |s: &mut WindowShell| s.session_mut().find.query.focused = true, t).w_full();
    if !s.find.query.text.is_empty() {
        let clear = field_clear("find-clear", "Clear the search", t).on_press(|w: &mut WindowShell| w.session_mut().clear_find());
        boxed_field = boxed_field.child(clear);
    }
    let boxed_field = if s.find.focused() { boxed(boxed_field, t).border(size::BORDER, t.p.accent) } else { boxed(boxed_field, t) };
    let mut head = col().key("find-head").w_full().padding(t.space.sm).gap(t.space.sm).child(boxed_field);
    if s.find.shows_legend() {
        head = head.child(legend(s.data().has_remotes(), t));
    }
    // Suggestions at the caret take the pills' place while they show.
    let suggesting = matches!(s.find_popup(), Some((Popup::List(_), _)));
    let said = pills(&s.find.query.text);
    if !said.is_empty() && !suggesting {
        head = head.child(query_pills(said, t));
    }
    if !s.find.errors().is_empty() {
        let lines = s.find.errors().iter().enumerate().map(|(at, e)| {
            text(e.clone()).key(format!("find-error-{at}")).wrap().w_full().font(t.font.control).color(t.p.tone(Tone::Danger))
        });
        head = head.child(col().key("find-errors").role("alert").w_full().gap(t.space.xxs).children(lines));
    }
    let pane = col().child(head).child(hairline(t));
    match results::results(s, t) {
        Some(results) => pane.child(results),
        None => pane,
    }
}

/// How the query parses, one bordered pill a narrowing, then what Return does.
fn query_pills(said: Vec<String>, t: &Theme) -> El {
    let pill = |at: usize, says: String| {
        row()
            .key(format!("find-pill-{at}"))
            .px(t.space.xs)
            .py(t.space.xxs)
            .radius(radii::CONTROL)
            .fill(t.p.bg)
            .border(size::BORDER, t.p.border)
            .child(text(says).key("text").font(t.font.caption).color(t.p.muted))
    };
    let hint = row().px(t.space.xs).py(t.space.xxs).child(text("⏎ to search").font(t.font.caption).color(t.p.muted));
    row()
        .key("find-pills")
        .w_full()
        .flex_wrap()
        .gap(t.space.xs)
        .center_y()
        .children(said.into_iter().enumerate().map(|(at, says)| pill(at, says)))
        .child(hint)
}

/// Every operator and what it narrows to, in a bordered box; a press adds it to the query.
fn legend(remotes: bool, t: &Theme) -> El {
    let rows = operators_offered(remotes).map(|(key, says)| {
        let op = *key;
        button(row().key(format!("legend:{op}")).label(format!("Add {op}:")).w_full().px(t.space.xs).py(t.space.xxs).gap(t.space.sm))
            .radius(radii::CONTROL)
            .hover_fill(t.p.hover)
            .on_press(move |s: &mut WindowShell| s.session_mut().insert_operator(op))
            .child(text(format!("{op}:")).w(size::LEGEND_KEY_W).font(t.font.mono_small).color(t.p.accent))
            .child(text(*says).shrink().truncate().font(t.font.control).color(t.p.muted))
    });
    let free = "Free text matches messages; quote a phrase. Return searches.";
    col()
        .key("find-legend")
        .w_full()
        .padding(t.space.sm)
        .gap(t.space.xxs)
        .radius(radii::CONTROL)
        .fill(t.p.bg)
        .border(size::BORDER, t.p.border)
        .preserve_focus_on_press(true)
        .child(text("Search options").font(t.font.control_strong).color(t.p.text))
        .child(text(free).wrap().w_full().font(t.font.control).color(t.p.muted))
        .children(rows)
}
