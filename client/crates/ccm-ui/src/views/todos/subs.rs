//! What a todo's page says of its place among others: the link to its parent over its title, and under its text its
//! sub-todos, each to tick or open where it stands, with a line that adds one.

use crate::WindowShell;
use ccm_domain::backend::todos::TodoItem;
use rune::{El, Key, KeyEvent, Tx, col, el, row, text};

use super::super::parts::{button, glyph, input};
use super::detail::{active, conflict};
use super::row::{self as todo_row, Ring};
use crate::list::todos::claim_says;
use crate::state::TodosState;
use crate::state::todos::Field;
use crate::tokens::glyphs::{ARROW_UP, PLUS};
use crate::tokens::{Theme, opacity, radii, size};

/// `↑ Ship the nested list`, in the title's column.
pub(super) fn parent(s: &TodosState, item: &TodoItem, t: &Theme) -> Option<El> {
    let parent = s.parent_of(item)?;
    let label = format!("Go to its parent: {}", parent.title);
    let link = button(row().key("todo-parent").label(label).px(t.space.sm).h(size::TOOL).gap(t.space.xs).center_y())
        .shrink()
        .min_w(size::ZERO)
        .radius(radii::CONTROL)
        .hover_fill(t.p.hover)
        .on_press(|w: &mut WindowShell| w.todos_mut().go_to_parent())
        .child(glyph(&ARROW_UP, size::META_ICON).color(t.p.muted))
        .child(text(parent.title.clone()).key("value").shrink().truncate().font(t.font.item).color(t.p.muted));
    Some(row().w_full().child(link))
}

pub(super) fn subs(s: &TodosState, item: &TodoItem, t: &Theme) -> El {
    let head = s.tree().progress(&item.id).map(|progress| {
        let head = text("Sub-todos").key("subs-head").font(t.font.item_strong).color(t.p.text);
        let count = text(progress.text()).key("count").font(t.font.item).color(t.p.muted);
        row().w_full().px(t.space.sm).pb(t.space.xs).gap(t.space.sm).center_y().child(head).child(count)
    });
    let rows = s.sub_todos(item).into_iter().map(|sub| line(s, sub, t));
    let rows: Vec<El> = rows.collect();
    let last = field(s, t).unwrap_or_else(|| add(t));
    col().key("todo-subs").w_full().children(head).children(rows).child(last)
}

/// A line of the section, as tall as a fact's and inset as text is.
fn shape(key: String, t: &Theme) -> El {
    row().key(key).w_full().min_h(t.todo_fact_h()).px(t.space.sm).gap(t.space.sm).center_y().radius(radii::CONTROL)
}

fn line(s: &TodosState, sub: &TodoItem, t: &Theme) -> El {
    let open = sub.done_at_ms.is_none();
    let font = t.font.item;
    let held = claim_says(sub, s.projects(), |id| s.session(id), s.sessions_listed());
    let ring = Ring::of(sub, held.as_ref().and_then(|c| c.status));
    let (ticked, opened) = (sub.id.clone(), sub.id.clone());
    let tick = todo_row::tick(&sub.id, &sub.title, font, ring, move |w| w.todos_mut().finish(&ticked), t);
    let ink = if open { t.p.text } else { t.p.muted };
    let title = text(sub.title.clone()).key("title").shrink().min_w(size::ZERO).truncate().font(font).color(ink);
    let quiet = |key: &str, says: String| text(says).key(key).font(t.font.detail).color(t.p.muted);
    let who = held.map(|c| quiet("who", format!("· {}", c.workspace)).shrink().truncate().min_w(t.min_text_w()));
    let nested = s.tree().progress(&sub.id).map(|progress| quiet("nested", progress.text()).label("Its own sub-todos"));
    button(shape(format!("sub:{}", sub.id), t).label(sub.title.clone()))
        .hover_fill(t.p.hover)
        .on_press(move |w: &mut WindowShell| w.todos_mut().go_to(&opened))
        .child(tick)
        .child(row().grow(size::FILL).min_w(size::ZERO).gap(t.space.xs).center_y().child(title).children(who))
        .children(nested)
}

fn add(t: &Theme) -> El {
    let mark = row().size(size::CHECKBOX, size::CHECKBOX).center().child(glyph(&PLUS, size::META_ICON).color(t.p.muted));
    button(shape("todo-sub-add".to_owned(), t).label("Add a sub-todo (S)").help("Add a sub-todo (S)"))
        .hover_fill(t.p.hover)
        .on_press(|w: &mut WindowShell| w.todos_mut().edit(Field::Sub))
        .child(mark)
        .child(text("Add sub-todo").key("value").font(t.font.item).color(t.p.muted))
}

/// The line while one is typed: a ring as it will have, the title, and while the store is at it, that it is.
fn field(s: &TodosState, t: &Theme) -> Option<El> {
    let draft = s.draft(Field::Sub)?;
    let says = "What’s the next step?";
    let title = input(&draft.edit, t.font.item, Field::Sub.key(), "Add a sub-todo", says, t)
        .placeholder(says, t.p.muted)
        .single_line()
        .pl(t.space.xs)
        // What is on its way stays as it was sent, and the field keeps the keyboard for the next.
        .read_only(draft.saving())
        .on_edit(|w: &mut WindowShell| w.todos_mut().draft_edit(Field::Sub))
        .on_input_change(|w: &mut WindowShell, tx: &mut Tx| w.todos_mut().draft_typed(Field::Sub, tx))
        .on_focus_change(|w: &mut WindowShell, focused: bool, _tx: &mut Tx| {
            if !focused {
                w.todos_mut().field_left(Field::Sub);
            }
        })
        .on_submit(|w: &mut WindowShell, _tx: &mut Tx| w.todos_mut().add(Field::Sub))
        .on_input_key(|w: &mut WindowShell, ev: &KeyEvent, tx: &mut Tx| {
            let leaves = matches!(ev.key, Key::Escape);
            if leaves {
                w.todos_mut().revert(Field::Sub, tx);
            }
            leaves
        });
    let title = active(title, draft, t).grow(size::FILL).min_w(size::ZERO);
    let title = if draft.saving() { title.opacity(opacity::DISABLED_SOFT) } else { title };
    let adding = draft.saving().then(|| text("Adding…").key("sub-adding").role("status").font(t.font.detail).color(t.p.muted));
    let ring = row().child(todo_row::ring(Ring::Open, t));
    let line = shape("todo-sub-new".to_owned(), t).gap(t.space.xs).child(ring).child(title).children(adding);
    let under = conflict(s, Field::Sub, t).map(|says| row().w_full().px(t.space.sm).child(el().w(size::CHECKBOX)).child(says));
    // Keyed, so it keeps the keyboard as the rows over it change.
    Some(col().key("todo-sub-line").w_full().gap(t.space.xs).child(line).children(under))
}
