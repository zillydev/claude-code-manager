//! The right pane: the selected todo as a page. Its title, facts, text, files and notes stand in one centred column, and
//! each is edited where it stands without moving a line; under the field it is about, the choice a draft waits on.

use crate::WindowShell;
use ccm_domain::backend::todos::TodoItem;
use rune::{El, Key, KeyEvent, Span, Tx, auto_grow, col, el, rich, row, text};
use rune_kit::Markdown;

use super::super::parts::{button, chip, glyph, input, padded_scrolling, slim_scrolling, tool};
use super::controls::{neutral, quiet};
use super::row::{self as todo_row, Ring};
use super::{bar, files, notes, subs};
use crate::list::todos::{actor, claim_says, dated};
use crate::state::TodosState;
use crate::state::todos::{Draft, Field, MenuKind};
use crate::tokens::glyphs::chat::TRIANGLE_ALERT;
use crate::tokens::glyphs::{CLOSE, COPY, PLUS};
use crate::tokens::markdown::styles;
use crate::tokens::{TODO_LINES, Theme, Tone, ems, opacity, radii, size};
use crate::transcript::paths::is_path;

pub(super) fn detail(s: &TodosState, t: &Theme) -> El {
    let pane = col().key("todo-pane").w_full().grow(size::FILL).min_h(size::ZERO).fill(t.p.bg);
    let pane = pane
        .accepts_files(|_| true)
        .on_drop_hover(|w: &mut WindowShell, over: bool, _tx: &mut Tx| w.todos_mut().files.over = over)
        .on_drop_files(|w: &mut WindowShell, paths: &[std::path::PathBuf], _tx: &mut Tx| {
            let s = w.todos_mut();
            s.files.over = false;
            s.attach_files(paths.to_vec());
        });
    let pane = pane.child(bar::todo_bar(s, s.selected(), t));
    let Some(item) = s.selected() else {
        return match s.selected_id() {
            Some(id) if s.has_drafts_on(id) => pane.child(col().w_full().padding(t.space.xl).child(lost(s, t))),
            _ => pane.child(nothing(t)),
        };
    };
    // Every block but a field is inset as a field's own text is, so they share one left edge.
    let inset = |e: El| col().w_full().px(t.space.sm).child(e);
    let head = col()
        .key("todo-head")
        .w_full()
        .gap(t.space.xs)
        .children(subs::parent(s, item, t))
        .children(finished(s, item, t).map(inset))
        .child(title(s, item, t))
        .children(conflict(s, Field::Title, t).map(inset));
    let words = words(s, item, t).map(|words| col().w_full().gap(t.space.sm).child(words).children(conflict(s, Field::Body, t).map(inset)));
    let page = col()
        .key("todo-body")
        .w_full()
        .max_w(t.em(ems::TODO_READING) + 2.0 * t.space.xl)
        .px(t.space.xl - t.space.sm)
        .pt(t.space.lg)
        .pb(t.space.xl)
        .gap(t.space.lg)
        .child(col().w_full().gap(t.space.sm).child(head).child(inset(facts(s, item, t))))
        .children(words)
        .child(subs::subs(s, item, t))
        .children(files::files(s, item, t))
        .child(notes::notes(s, item, t))
        .child(inset(dates(s, item, t)));
    // A new todo starts at its top: the scroll is this todo's own.
    let viewport = col().key(format!("todo-detail:{}", item.id)).w_full().grow(size::FILL).min_h(size::ZERO).items_center();
    pane.child(slim_scrolling(viewport.child(page), t))
}

fn nothing(t: &Theme) -> El {
    let says = text("Pick a todo in the list").key("todo-none").font(t.font.item).color(t.p.muted);
    col().w_full().grow(size::FILL).center().child(says)
}

/// `✓ Done Dec 28, 14:02 by audit-ws · fix-pass`.
fn finished(s: &TodosState, item: &TodoItem, t: &Theme) -> Option<El> {
    let at = dated(item.done_at_ms?, s.now_ms(), &|at| s.offset(at));
    let by = actor(item.done_by.as_ref(), s.projects(), |id| s.session(id)).text();
    let says = text(format!("Done {at} by {by}")).key("todo-finished").wrap().shrink().font(t.font.item).color(t.p.muted);
    Some(row().key("todo-finished-line").w_full().gap(t.space.sm).center_y().child(todo_row::done_mark(t)).child(says))
}

/// `Created Dec 6 · Changed Dec 7, 14:40`, the page's last line.
fn dates(s: &TodosState, item: &TodoItem, t: &Theme) -> El {
    let at = |ms| dated(ms, s.now_ms(), &|at| s.offset(at));
    let created = at(item.created_at_ms).split(',').next().unwrap_or_default().to_owned();
    let says = text(format!("Created {created} · Changed {}", at(item.updated_at_ms))).key("todo-dates");
    says.wrap().font(t.font.detail).color(t.p.muted)
}

/// A field of the todo as its element edits it, saving when it is left.
fn editing(el: El, field: Field) -> El {
    el.on_edit(move |w: &mut WindowShell| w.todos_mut().draft_edit(field))
        .on_input_change(move |w: &mut WindowShell, tx: &mut Tx| w.todos_mut().draft_typed(field, tx))
        .on_input_paste(|w: &mut WindowShell, content, _tx: &mut Tx| w.todos_mut().attach_pasted(content))
        .on_focus_change(move |w: &mut WindowShell, focused: bool, _tx: &mut Tx| {
            if !focused {
                w.todos_mut().field_left(field);
            }
        })
}

/// The box a field and its text at rest share, so going into one moves nothing: only its fill and edge change.
fn box_of(el: El, t: &Theme) -> El {
    el.w_full().radius(radii::CONTROL).border(size::BORDER, t.p.clear)
}

/// A field in that box: filled while it has the keyboard, edged in amber while it waits on a choice.
pub(super) fn active(el: El, draft: &Draft, t: &Theme) -> El {
    let el = box_of(el, t);
    let el = if draft.edit.focused { el.fill(t.p.hover) } else { el };
    if draft.stuck() { el.border(size::BORDER, t.p.warning) } else { el }
}

/// Text at rest in that box, which a press on it edits.
fn at_rest(key: &str, label: &str, says: El, field: Field, t: &Theme) -> El {
    let shape = col().key(key).label(label).px(t.space.sm).py(t.space.xs);
    button(box_of(shape, t)).hover_fill(t.p.hover).on_press(move |w: &mut WindowShell| w.todos_mut().edit(field)).child(says)
}

fn title(s: &TodosState, item: &TodoItem, t: &Theme) -> El {
    let font = t.font.t.heading[1];
    if let Some(draft) = s.draft(Field::Title) {
        let field = input(&draft.edit, font, Field::Title.key(), "Title", "Title", t)
            .on_submit(|_: &mut WindowShell, tx: &mut Tx| tx.blur())
            .on_input_key(|w: &mut WindowShell, ev: &KeyEvent, tx: &mut Tx| match ev.key {
                Key::Escape => {
                    w.todos_mut().revert(Field::Title, tx);
                    true
                }
                Key::Tab if !ev.mods.shift => {
                    w.todos_mut().edit(Field::Body);
                    true
                }
                _ => false,
            });
        return active(padded_scrolling(auto_grow(editing(field, Field::Title), 1, TODO_LINES.0), t), draft, t);
    }
    let says = text(item.title.clone()).key("todo-title").w_full().wrap().wrap_anywhere().font(font).color(t.p.text);
    if !s.editable(Field::Title) {
        let says = says.selectable(true).selection_color(t.p.text_selection);
        return box_of(col().px(t.space.sm).py(t.space.xs), t).child(says);
    }
    at_rest("todo-title-edit", "Edit title (E)", says, Field::Title, t)
}

/// A quiet label in its column, then what it names on lines of the same height.
fn fact(key: &str, label: &str, value: El, t: &Theme) -> El {
    let label = text(label.to_owned()).key("label").font(t.font.item).color(t.p.muted);
    let label = row().w(t.em(ems::TODO_LABEL)).h(t.todo_fact_h()).center_y().child(label);
    row().key(key).w_full().items_start().child(label).child(value.grow(size::FILL).min_w(size::ZERO).min_h(t.todo_fact_h()))
}

fn facts(s: &TodosState, item: &TodoItem, t: &Theme) -> El {
    let open = item.done_at_ms.is_none();
    // The blocker menu hangs from the row, so the first blocker is picked under an empty one.
    let adding = s.menu.as_ref().is_some_and(|m| m.kind == MenuKind::Blocker);
    col()
        .key("todo-facts")
        .w_full()
        .children(open.then(|| fact("todo-claim", "Claimed by", claim(s, item, t), t)))
        .child(fact("todo-tags", "Tags", tags(s, item, t), t))
        .children((!item.blocked_by.is_empty() || adding).then(|| fact("todo-blocked", "Blocked by", blockers(s, item, t), t)))
}

/// Shown while the pointer or the keyboard is on its row.
fn revealed(el: El) -> El {
    el.group_opacity(opacity::HIDDEN, opacity::SHOWN)
}

/// Who works on it. Nothing here leads to a chat: the buttons copy what names it and let it go.
fn claim(s: &TodosState, item: &TodoItem, t: &Theme) -> El {
    let line = row().gap(t.space.xs).center_y().hover_group();
    let Some(says) = claim_says(item, s.projects(), |id| s.session(id), s.sessions_listed()) else {
        // A workspace's own todo is taken from its session, which this window has none of.
        if item.workspace.is_some() {
            return line.child(text("Nobody").key("unclaimed").font(t.font.item).color(t.p.muted));
        }
        let shape = row().key("todo-claim-for").label("Claim for a workspace (C)").help("Claim for a workspace (C)").radius(radii::CONTROL);
        let take = button(shape).hover_fill(t.p.hover).on_press(|w: &mut WindowShell| w.todos_mut().open_menu(MenuKind::Claim));
        return line.child(take.child(text("Claim for…").key("value").font(t.font.item).color(t.p.muted)));
    };
    let copy = says.ended.is_none().then(|| {
        let what = if says.session.is_some() { "Copy the session’s id" } else { "Copy the workspace’s name" };
        let copy = tool("todo-copy-claim", what, &COPY, t).help(what);
        revealed(copy.on_press(|w: &mut WindowShell, tx: &mut Tx| w.todos_mut().copy_claim(tx)))
    });
    let release = quiet("todo-release", "Release the claim (C)", "Release", Tone::Muted, t);
    let release = revealed(release.on_press(|w: &mut WindowShell| w.todos_mut().release()));
    let tone = if says.quiet { Tone::Muted } else { Tone::Text };
    line.child(todo_row::claim(&says, true, tone, false, t.font.item, t)).children(copy).child(release)
}

fn tags(s: &TodosState, item: &TodoItem, t: &Theme) -> El {
    let add = tool("todo-tags-add", "Change tags (T)", &PLUS, t).size(size::MORE, size::MORE).help("Change tags (T)");
    let add = add.on_press(|w: &mut WindowShell| w.todos_mut().open_menu(MenuKind::Tags));
    row().flex_wrap().gap(t.space.xs).center_y().children(s.tags_of(item).iter().map(|tag| chip(tag, "", t))).child(add)
}

/// Each todo it waits for: open ones with their ring, finished ones ticked, and on an open todo an × that lets one go.
fn blockers(s: &TodosState, item: &TodoItem, t: &Theme) -> El {
    let open = item.done_at_ms.is_none();
    let rows = item.blocked_by.iter().map(|id| {
        let waits = item.unmet_blockers.contains(id);
        let blocker = s.item(id);
        let mark = if waits { todo_row::ring(blocker.map_or(Ring::Open, |b| Ring::of(b, None)), t) } else { todo_row::done_mark(t) };
        let title = blocker.map_or_else(|| "a removed todo".to_owned(), |b| b.title.clone());
        let title = text(title).key("title").shrink().truncate().font(t.font.item).color(if waits { t.p.text } else { t.p.muted });
        let gone = id.clone();
        let remove = open.then(|| {
            let remove = tool("unblock", &format!("Stop waiting for {id}"), &CLOSE, t).size(size::MORE, size::MORE);
            revealed(remove.on_press(move |w: &mut WindowShell| w.todos_mut().unblock(&gone)))
        });
        let line = row().key(format!("blocker:{id}")).w_full().h(t.todo_fact_h()).gap(t.space.sm).center_y().hover_group();
        line.child(mark).child(title).children(remove)
    });
    let none = item.blocked_by.is_empty().then(|| {
        let none = text("Pick what it waits for").key("no-blockers").font(t.font.item).color(t.p.muted);
        row().h(t.todo_fact_h()).center_y().child(none)
    });
    col().children(none).children(rows)
}

/// The todo's text: Markdown, whose files open where they stand; a press edits it. None on a finished todo with none.
fn words(s: &TodosState, item: &TodoItem, t: &Theme) -> Option<El> {
    if let Some(draft) = s.draft(Field::Body) {
        let field = input(&draft.edit, t.font.t.prose, Field::Body.key(), "Text", "Details, in Markdown", t)
            .on_submit(|w: &mut WindowShell, tx: &mut Tx| {
                w.todos_mut().draft_edit(Field::Body).insert("\n");
                w.todos_mut().draft_typed(Field::Body, tx);
            })
            .on_input_key(|w: &mut WindowShell, ev: &KeyEvent, tx: &mut Tx| match ev.key {
                Key::Enter if ev.mods.cmd => {
                    tx.blur();
                    true
                }
                Key::Escape => {
                    w.todos_mut().revert(Field::Body, tx);
                    true
                }
                _ => false,
            });
        return Some(active(padded_scrolling(auto_grow(editing(field, Field::Body), 1, TODO_LINES.1), t), draft, t));
    }
    let edits = s.editable(Field::Body);
    let Some(body) = item.body.as_deref() else {
        let says = text("Add details…").font(t.font.t.prose).color(t.p.muted);
        return edits.then(|| at_rest("todo-body-add", "Add details", says, Field::Body, t));
    };
    let shown = markdown("todo-text", body, t);
    if edits {
        return Some(at_rest("todo-text-edit", "Edit the text", shown, Field::Body, t));
    }
    Some(box_of(col().px(t.space.sm).py(t.space.xs), t).child(shown))
}

/// `src` in the reading style, its links and the files its code names pressable.
pub(super) fn markdown(key: &str, src: &str, t: &Theme) -> El {
    let accent = t.p.accent;
    Markdown::new(src)
        .wrap_anywhere(true)
        .wrap_code(true)
        .hard_breaks(true)
        .code_link(accent, |code: &str| is_path(code).then(|| code.trim().to_owned()))
        .on_link_tx(|w: &mut WindowShell, url: &str, tx: &mut Tx| w.todos_mut().open_link(url, tx))
        .render(&styles(t).prose.style)
        .key(key)
        .w_full()
}

/// What `field`'s draft waits on, under it: the other text, or why the save failed.
pub(super) fn conflict(s: &TodosState, of: Field, t: &Theme) -> Option<El> {
    let (field, draft) = s.stuck_draft().filter(|(field, _)| *field == of)?;
    let (title, why, keep, drop) = match (&draft.theirs, &draft.failed) {
        (Some(theirs), _) => (
            format!("The {} changed while you were editing", field.name()),
            format!("Last changed by {} at {}. Yours is untouched and not saved yet.", theirs.by, theirs.at),
            "Keep mine",
            "Load theirs",
        ),
        (None, Some(error)) => (format!("The {} was not saved", field.name()), error.clone(), "Try again", "Drop mine"),
        (None, None) => return None,
    };
    let theirs = draft.theirs.as_ref().map(|theirs| {
        let says = format!("Theirs: {}", if theirs.text.is_empty() { "(empty)" } else { &theirs.text });
        rich(says, vec![Span::new(0, "Theirs:".len()).color(t.p.text)])
            .key("conflict-theirs")
            .w_full()
            .max_lines(3)
            .font(t.font.detail)
            .color(t.p.muted)
    });
    let drop = quiet("conflict-load", drop, drop, Tone::Text, t).on_press(move |w: &mut WindowShell| w.todos_mut().load_theirs(field));
    let keep = neutral("conflict-keep", keep, keep, t).on_press(move |w: &mut WindowShell| w.todos_mut().keep_mine(field));
    Some(alert("todo-conflict", &title, &why, theirs, [keep, drop], t))
}

/// An amber-railed row: a title, why under it, more, and its buttons at the right, or under the words where those would
/// go narrow.
fn alert(key: &str, title: &str, why: &str, more: Option<El>, choices: [El; 2], t: &Theme) -> El {
    let title = text(title.to_owned()).key("title").shrink().wrap().font(t.font.control_bold).color(t.p.text);
    let head = row().w_full().gap(t.space.sm).center_y().child(glyph(&TRIANGLE_ALERT, size::META_ICON).color(t.p.warning)).child(title);
    let words = col()
        .grow(size::FILL)
        .min_w(size::TODO_CONFLICT_W)
        .gap(t.space.xs)
        .child(head)
        .child(text(why.to_owned()).key("why").w_full().wrap_anywhere().font(t.font.detail).color(t.p.muted))
        .children(more);
    let choices = row().gap(t.space.xs).center_y().children(choices);
    let line = row().grow(size::FILL).min_w(size::ZERO).py(t.space.xs).flex_wrap().justify_end().gap(t.space.sm).center_y();
    let line = line.child(words).child(choices);
    let rail = el().w(size::ROW_RAIL).self_stretch().radius(radii::PILL).fill(t.p.warning);
    row().key(key).role("alert").w_full().py(t.space.xs).gap(t.space.md).child(rail).child(line)
}

/// The todo is gone and text typed for it is not: it can be copied before it is dropped.
fn lost(s: &TodosState, t: &Theme) -> El {
    let typed: Vec<String> =
        Field::ALL.into_iter().filter_map(|f| Some(s.draft(f)?.edit.text.trim().to_owned())).filter(|x| !x.is_empty()).collect();
    let typed = typed.join("\n\n");
    let copied = typed.clone();
    let copy =
        neutral("lost-copy", "Copy my text", "Copy my text", t).on_press(move |_: &mut WindowShell, tx: &mut Tx| tx.copy(copied.clone()));
    let drop_ = quiet("lost-drop", "Drop it", "Drop it", Tone::Danger, t).on_press(|w: &mut WindowShell| w.todos_mut().drop_lost());
    let more = text(typed).key("lost-text").w_full().wrap_anywhere().font(t.font.item).color(t.p.text);
    alert("todo-lost", "This todo was deleted", "What you typed for it was not saved.", Some(more), [copy, drop_], t)
}
