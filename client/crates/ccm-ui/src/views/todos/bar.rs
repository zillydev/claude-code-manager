//! The header over each pane, holding only what acts on that pane. Over the list: what it lists, its two tabs, search and
//! New, and a second line while something narrows it. Over the todo: where it lives, its id, and what finishes it; with
//! the todo alone in a narrow window, the way back and its place in the list as well.

use crate::WindowShell;
use ccm_domain::backend::todos::{TodoItem, TodoScope};
use rune::{El, Tx, col, el, row, text};

use super::super::parts::{boxed, button, field_clear, field_line, glyph, input, tool};
use super::controls::primary;
use crate::list::todos::{home_of, place, scope_name};
use crate::state::TodosState;
use crate::state::todos::{MenuKind, Purpose, SEARCH, When};
use crate::tokens::glyphs::chat::{CHEVRON_DOWN, PAPERCLIP};
use crate::tokens::glyphs::{ARROW_DOWN, ARROW_UP, CHECK, CHEVRON_LEFT, CHEVRON_RIGHT, FIND, MORE, PLUS};
use crate::tokens::{Theme, radii, size};

pub(super) fn list_bar(s: &TodosState, t: &Theme) -> El {
    let on = s.searching();
    let find = tool("todos-find", "Search todos (/)", &FIND, t).help("Search (/)").checked(on).preserve_focus_on_press(true);
    let find = if on { find.fill(t.p.highlight) } else { find };
    let new = primary("todos-new", "New todo (N)", Some(&PLUS), "New", None, t)
        .help("New todo (N)")
        .on_press(|w: &mut WindowShell| w.todos_mut().open_new());
    let line = row()
        .key("todos-bar")
        .w_full()
        .min_h(t.header_h)
        .pl(t.todo_edge() - t.space.xs)
        .pr(t.space.md)
        .gap(t.space.sm)
        .center_y()
        .child(scope(s, t))
        .child(tabs(s, t))
        .child(el().grow(size::FILL))
        .child(find.on_press(|w: &mut WindowShell| w.todos_mut().toggle_search()))
        .child(new);
    col().w_full().child(line).children(narrowing(s, t))
}

/// The window's scope as its title, which opens the picker.
fn scope(s: &TodosState, t: &Theme) -> El {
    let says = match s.scope() {
        TodoScope::All => "All todos".to_owned(),
        scope => scope_name(scope, s.projects()),
    };
    let label = "What this window lists (⌘P)";
    button(row().key("todos-scope").label(label).help(label).shrink().min_w(size::ZERO).h(size::TOOL).px(t.space.xs).gap(t.space.xs))
        .center_y()
        .radius(radii::CONTROL)
        .hover_fill(t.p.hover)
        .on_press(|w: &mut WindowShell| w.todos_mut().open_picker(Purpose::View))
        .child(text(says).key("value").shrink().truncate().font(t.font.item_strong).color(t.p.text))
        .child(glyph(&CHEVRON_DOWN, size::META_ICON).color(t.p.muted))
}

/// `Open 34 | Done` in one track, the tab shown filled.
fn tabs(s: &TodosState, t: &Theme) -> El {
    let tab = |key: &str, says: &str, count: Option<usize>, help: &str, done: bool| {
        let on = s.done_tab() == done;
        let shape = row().key(key).label(says).help(help).h(size::MORE).px(t.space.sm).gap(t.space.xs).center_y().radius(radii::CONTROL);
        let shape = button(shape).role("tab").checked(on).on_press(move |w: &mut WindowShell| w.todos_mut().show_tab(done));
        let shape = if on { shape.fill(t.p.highlight) } else { shape.hover_fill(t.p.hover) };
        let ink = if on { t.p.text } else { t.p.muted };
        let count = count.map(|n| text(n.to_string()).key("count").font(t.font.t.tabular).color(t.p.muted_on(on)));
        shape.child(text(says.to_owned()).key("value").font(t.font.control_strong).color(ink)).children(count)
    };
    row()
        .key("todos-tabs")
        .role("tablist")
        .padding(t.space.xxs)
        .gap(t.space.xxs)
        .center_y()
        .radius(radii::MEDIUM)
        .fill(t.p.inset)
        .child(tab("todos-open", "Open", Some(s.open_count()), "Open todos (⌘1)", false))
        .child(tab("todos-done", "Done", None, "Finished todos (⌘2)", true))
}

/// The line under the header while a search or a tag narrows the list, or the days a finished one covers can.
fn narrowing(s: &TodosState, t: &Theme) -> Option<El> {
    let on = s.searching();
    let tagging = s.menu.as_ref().is_some_and(|m| m.kind == MenuKind::TagFilter);
    let tags = on || tagging || !s.tag_filter().is_empty();
    if !tags && !s.done_tab() {
        return None;
    }
    let tags = tags.then(|| {
        let picked = !s.tag_filter().is_empty();
        let clear = picked
            .then(|| field_clear("todos-tags-clear", "Clear the tag filter", t).on_press(|w: &mut WindowShell| w.todos_mut().clear_tags()));
        let pick = opener("todos-tags", "Filter by tag (F)", &tags_label(s), picked, t);
        row()
            .gap(t.space.xxs)
            .center_y()
            .child(pick.on_press(|w: &mut WindowShell| w.todos_mut().open_menu(MenuKind::TagFilter)))
            .children(clear)
    });
    let when = s.done_tab().then(|| {
        opener("todos-when", "When it was finished", &s.when().label(), s.when() != When::Any, t)
            .on_press(|w: &mut WindowShell| w.todos_mut().open_menu(MenuKind::When))
    });
    let lead = match (on, s.done_tab()) {
        (true, _) => search(s, t),
        (false, true) => text(finished(s)).key("todos-count").truncate().font(t.font.detail).color(t.p.muted),
        (false, false) => el(),
    };
    let line = row().key("todos-narrowing").w_full().pl(t.todo_edge()).pr(t.space.md).pb(t.space.sm).gap(t.space.sm).center_y();
    Some(line.child(lead.grow(size::FILL).min_w(size::ZERO)).children(tags).children(when))
}

/// `14 done · 3 workspaces`, over what the list shows.
fn finished(s: &TodosState) -> String {
    let rows = s.list.leaves().filter_map(|leaf| s.item(&leaf.id));
    let (mut done, mut by) = (0, std::collections::BTreeSet::new());
    for item in rows {
        done += 1;
        by.extend(item.done_by.as_ref().and_then(|b| b.workspace.as_deref()));
    }
    match by.len() {
        0 => format!("{done} done"),
        1 => format!("{done} done · 1 workspace"),
        n => format!("{done} done · {n} workspaces"),
    }
}

/// `Tags`, or the filter's first with how many more.
fn tags_label(s: &TodosState) -> String {
    match (s.tag_filter().first(), s.tag_filter().len()) {
        (None, _) => "Tags".to_owned(),
        (Some(first), 1) => format!("#{first}"),
        (Some(first), n) => format!("#{first} +{}", n - 1),
    }
}

/// A quiet button that opens a menu under it, in the accent while what it picks is on. A press leaves the search field its
/// keyboard: an empty one that lost it would take this button's line away before the press landed.
fn opener(key: &str, label: &str, says: &str, on: bool, t: &Theme) -> El {
    let ink = if on { t.p.accent } else { t.p.muted };
    button(row().key(key).label(label).help(label).h(size::TOOL).px(t.space.xs).gap(t.space.xs).center_y().radius(radii::CONTROL))
        .preserve_focus_on_press(true)
        .hover_fill(t.p.hover)
        .child(text(says.to_owned()).key("value").font(t.font.control).color(ink))
        .child(glyph(&CHEVRON_DOWN, size::META_ICON).color(ink))
}

fn search(s: &TodosState, t: &Theme) -> El {
    let field = input(&s.search, t.font.control, SEARCH, "Search todos (/)", "Search", t)
        .single_line()
        .grow(size::FILL)
        .min_w(size::ZERO)
        .pl(t.space.xs)
        .on_edit(|w: &mut WindowShell| &mut w.todos_mut().search)
        .on_input_change(|w: &mut WindowShell, _tx: &mut Tx| w.todos_mut().search_changed())
        .on_focus_change(|w: &mut WindowShell, focused: bool, _tx: &mut Tx| {
            if !focused {
                w.todos_mut().search_left();
            }
        })
        .on_submit(|_: &mut WindowShell, tx: &mut Tx| tx.blur())
        .on_input_key(|w: &mut WindowShell, ev, tx| match ev.key {
            rune::Key::Escape => {
                w.todos_mut().clear_search();
                tx.blur();
                true
            }
            rune::Key::Down => {
                tx.blur();
                w.todos_mut().step(true, tx);
                true
            }
            _ => false,
        });
    let line = field_line("todos-search-box", field, |w| w.todos_mut().search.focused = true, t).pl(t.space.sm);
    let clear = (!s.search.text.is_empty())
        .then(|| field_clear("todos-search-clear", "Clear the search", t).on_press(|w: &mut WindowShell| w.todos_mut().clear_search()));
    // The glyph stands before the field inside its box.
    let mark = glyph(&FIND, size::META_ICON).color(t.p.muted);
    let line = line.grow(size::FILL).min_w(size::ZERO).pl(size::ZERO);
    let shape = boxed(row().w_full().pl(t.space.sm).center_y().child(mark).child(line).children(clear), t);
    shape.border(size::BORDER, if s.search.focused { t.p.accent } else { t.p.border })
}

pub(super) fn todo_bar(s: &TodosState, item: Option<&TodoItem>, t: &Theme) -> El {
    let alone = s.alone();
    let back = alone.then(|| {
        let label = format!("Back to {} (esc)", if s.done_tab() { "Done" } else { "Open" });
        tool("todo-back", &label, &CHEVRON_LEFT, t).help(label.clone()).on_press(|w: &mut WindowShell| w.todos_mut().undrill())
    });
    let place = s.list.place().filter(|_| alone);
    let place = place.map(|(at, of)| text(format!("{at} of {of}")).key("todo-place").font(t.font.t.tabular).color(t.p.muted));
    let step = |key: &str, label: &str, icon, down: bool| {
        tool(key, label, icon, t).help(label).on_press(move |w: &mut WindowShell, tx: &mut Tx| w.todos_mut().step(down, tx))
    };
    let steps = alone.then(|| {
        let up = step("todo-previous", "Previous todo (↑)", &ARROW_UP, false);
        row().children(place).child(el().w(t.space.xs)).child(up).child(step("todo-next", "Next todo (↓)", &ARROW_DOWN, true)).center_y()
    });
    let bar = row().key("todo-bar").w_full().min_h(t.header_h).px(t.space.lg).gap(t.space.sm).center_y().children(back);
    let Some(item) = item else { return bar.child(el().grow(size::FILL)).children(steps) };
    let attach = tool("todo-attach", "Attach files", &PAPERCLIP, t)
        .help("Attach files, or drop or paste them here")
        .on_press(|w: &mut WindowShell, tx: &mut Tx| w.todos_mut().pick_files(tx));
    let more = tool("todo-more", "Every action (⌘K)", &MORE, t)
        .help("Every action (⌘K)")
        .on_press(|w: &mut WindowShell| w.todos_mut().open_menu(MenuKind::Actions));
    let id = item.id.clone();
    let finish = if item.done_at_ms.is_some() {
        primary("todo-reopen", "Reopen (X)", None, "Reopen", None, t)
    } else {
        primary("todo-done", "Mark done (X)", Some(&CHECK), "Mark done", None, t).help("Mark done (X)")
    };
    bar.child(trail(s, item, t))
        .child(el().grow(size::FILL))
        .children(steps)
        .child(row().center_y().child(attach).child(more))
        .child(finish.on_press(move |w: &mut WindowShell| w.todos_mut().finish(&id)))
}

/// `Personal › claude-code-manager › 3fa9c1`: where it lives, which a press changes, then its id, which one copies.
fn trail(s: &TodosState, item: &TodoItem, t: &Theme) -> El {
    // Alone in a narrow window it shares the line with the way back, so only the nearest name shows.
    let lives = if s.alone() {
        scope_name(&home_of(item), s.projects())
    } else {
        place(&item.space, item.repo.as_deref(), item.workspace.as_deref(), s.projects())
    };
    let link = |key: &str, label: &str| {
        button(row().key(key).label(label).help(label).px(t.space.xs).h(size::TOOL).center_y().radius(radii::CONTROL)).hover_fill(t.p.hover)
    };
    let next = || glyph(&CHEVRON_RIGHT, size::META_ICON).color(t.p.muted);
    let names = lives.split(" › ").enumerate().flat_map(|(at, name)| {
        let says = text(name.to_owned()).key(format!("place-{at}")).shrink().truncate().font(t.font.control).color(t.p.muted);
        (at > 0).then(next).into_iter().chain([says])
    });
    let says = row().key("value").shrink().min_w(size::ZERO).gap(t.space.xs).center_y().children(names);
    let scope = if item.done_at_ms.is_none() {
        let id = item.id.clone();
        link("todo-scope", "Move to… (M)")
            .on_press(move |w: &mut WindowShell| w.todos_mut().open_picker(Purpose::Move(id.clone())))
            .child(says)
    } else {
        row().key("todo-scope").px(t.space.xs).child(says)
    };
    let id = link("todo-id", &format!("Copy id {}", item.id))
        .on_press(|w: &mut WindowShell, tx: &mut Tx| w.todos_mut().copy_id(tx))
        .child(text(item.id.clone()).font(t.font.mono_control).color(t.p.muted));
    row().key("todo-trail").shrink().min_w(size::ZERO).center_y().child(scope.shrink().min_w(size::ZERO)).child(next()).child(id)
}
