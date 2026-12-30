//! A todo's notes as a thread, oldest first: each on the thin line down its left under who wrote it and when, and at its
//! end the field that adds one.

use crate::WindowShell;
use ccm_domain::backend::todos::TodoItem;
use rune::{El, Key, KeyEvent, Span, Tx, auto_grow, col, el, rich, row, text};

use super::super::parts::{input, padded_scrolling};
use super::detail::{active, conflict};
use crate::list::todos::{actor, dated};
use crate::state::TodosState;
use crate::state::todos::Field;
use crate::tokens::{NOTE_LINES, Theme, radii, size};

pub(super) fn notes(s: &TodosState, item: &TodoItem, t: &Theme) -> El {
    let count = (!item.notes.is_empty()).then(|| text(item.notes.len().to_string()).key("count").font(t.font.item).color(t.p.muted));
    let head = text("Notes").key("notes-head").font(t.font.item_strong).color(t.p.text);
    let head = row().gap(t.space.sm).center_y().child(head).children(count);
    let offset = |at| s.offset(at);
    let rows = item.notes.iter().enumerate().map(|(at, note)| {
        let who = actor(note.author.as_ref(), s.projects(), |id| s.session(id)).text();
        let by = rich(format!("{who} · {}", dated(note.at_ms, s.now_ms(), &offset)), vec![Span::new(0, who.len()).color(t.p.text)]);
        let by = by.key("by").truncate().font(t.font.detail).color(t.p.muted);
        let says = text(note.text.clone()).key("text").w_full().wrap_anywhere().font(t.font.t.bubble).color(t.p.text);
        let words = col().w_full().px(t.space.sm).pb(t.space.lg).gap(t.space.xxs).child(by);
        let words = words.child(says.selectable(true).selection_color(t.p.text_selection));
        on_thread(format!("note-{at}"), t.font.detail.line_px(), (at == 0, false), words, t)
    });
    let rows: Vec<El> = rows.collect();
    let head = col().w_full().px(t.space.sm).child(head);
    let thread = col().w_full().px(t.space.sm).children(rows).children(field(s, item.notes.is_empty(), t));
    col().key("todo-notes").w_full().pt(t.space.sm).gap(t.space.md).child(head).child(thread)
}

/// `words` beside the thread, whose line runs the row's whole height round a ring on the first line, `line` tall. It
/// starts at the `first` ring and ends at the `last`, where no note stands yet.
fn on_thread(key: String, line: f32, (first, last): (bool, bool), words: El, t: &Theme) -> El {
    let rule = || el().w(size::BORDER).fill(t.p.border);
    let ink = if last { t.p.border } else { t.p.muted };
    let ring = el().size(size::SWATCH, size::SWATCH).radius(radii::PILL).border(size::TODO_RING, ink);
    let over = if first { el() } else { rule() }.h((line - size::SWATCH) / 2.0);
    let under = (!last).then(|| rule().grow(size::FILL));
    let lane = col().w(size::CHECKBOX).self_stretch().items_center().child(over).child(ring).children(under);
    row().key(key).w_full().child(lane).child(words.grow(size::FILL).min_w(size::ZERO))
}

/// `first` is whether no note stands before it.
fn field(s: &TodosState, first: bool, t: &Theme) -> Option<El> {
    let draft = s.draft(Field::Note)?;
    let font = t.font.t.bubble;
    let field = input(&draft.edit, font, Field::Note.key(), "Add a note", "Add a note…", t)
        .placeholder("Add a note…", t.p.muted)
        .on_edit(|w: &mut WindowShell| w.todos_mut().draft_edit(Field::Note))
        .on_input_change(|w: &mut WindowShell, tx: &mut Tx| w.todos_mut().draft_typed(Field::Note, tx))
        .on_input_paste(|w: &mut WindowShell, content, _tx: &mut Tx| w.todos_mut().attach_pasted(content))
        .on_submit(|w: &mut WindowShell, _tx: &mut Tx| w.todos_mut().add(Field::Note))
        .on_input_key(|w: &mut WindowShell, ev: &KeyEvent, tx: &mut Tx| {
            let leaves = matches!(ev.key, Key::Escape);
            if leaves {
                w.todos_mut().revert(Field::Note, tx);
            }
            leaves
        });
    let field = active(padded_scrolling(auto_grow(field, 1, NOTE_LINES.1), t), draft, t);
    let words = col().w_full().gap(t.space.sm).child(field).children(conflict(s, Field::Note, t));
    Some(on_thread("note-new".to_owned(), font.line_px() + 2.0 * t.space.xs, (first, true), words, t))
}
