//! The left pane under its header: the groups and their rows, nothing-here in their place, and in a strip
//! under the list what ⌘Z takes back or why the last act failed.

use crate::WindowShell;
use ccm_domain::backend::todos::{TodoItem, TodoScope};
use rune::{El, Span, Tx, col, el, rich, row, text};

use super::super::parts::{button, glyph, hairline, notice, slim_scrolling};
use super::row::{self, Ring};
use crate::list::todos::{ClaimSays, Fold, Leaf, Row, actor, claim_says, clock};
use crate::state::TodosState;
use crate::state::todos::Stop;
use crate::tokens::glyphs::chat::{CHEVRON_DOWN, TRIANGLE_ALERT};
use crate::tokens::glyphs::{CHEVRON_RIGHT, CIRCLE_CHECK};
use crate::tokens::motion::STILL_GROWTH;
use crate::tokens::{Theme, Tone, ems, radii, size};

pub(super) fn list(s: &TodosState, t: &Theme) -> El {
    let pane = col().key("todos-list-pane").w_full().grow(size::FILL).min_h(size::ZERO);
    let unread = s.read_error().map(|why| {
        let says = format!("Can’t read the todos, so this shows them as last read. {why}");
        col().w_full().padding(t.space.sm).child(notice("todos-error", &says, Tone::Warning, None, t))
    });
    let pane = pane.children(unread);
    if s.list.rows().is_empty() {
        return pane.child(empty(s, t));
    }
    let theme = *t;
    let rows = col()
        .key("todo-rows")
        .w_full()
        .growth(STILL_GROWTH)
        .virtual_rows(
            s.list.rows().len(),
            t.todo_row_h,
            |w: &WindowShell, at| w.todos().list.row_key(at),
            move |w: &WindowShell, at| w.todos().list.rows().get(at).map_or_else(el, |r| line(w.todos(), at, r, &theme)),
        )
        .virtual_rows_version(s.list.version());
    let viewport = col().key("todos-list").role("listbox").label("Todos").w_full().grow(size::FILL).min_h(size::ZERO);
    let viewport = viewport.child(rows).child(el().key("list-foot").w_full().h(t.space.md).shrink_by(size::ZERO));
    pane.child(slim_scrolling(viewport, t))
}

fn line(s: &TodosState, at: usize, r: &Row, t: &Theme) -> El {
    match r {
        Row::NoRepo { count, .. } => head(s, at, "No repo", *count, repo_indent(s, t), t),
        Row::Head { says, count } => head(s, at, says, *count, size::ZERO, t),
        Row::Fold { of, says, count, open } => fold(s, at, of, says, *count, *open, t),
        Row::Todo(leaf) => s.item(&leaf.id).map_or_else(el, |item| todo(s, at, leaf, item, t)),
    }
}

/// The space over a heading: a group's after todos, none to speak of under the header or another heading.
fn over(s: &TodosState, at: usize, t: &Theme) -> f32 {
    let above = at.checked_sub(1).and_then(|i| s.list.rows().get(i));
    if matches!(above, Some(Row::Todo(_))) { t.space.lg } else { size::ZERO }
}

fn total(count: usize, t: &Theme) -> El {
    text(count.to_string()).key("count").font(t.font.t.tabular)
}

fn heading(name: El, count: El, indent: f32, t: &Theme) -> El {
    row()
        .w_full()
        .h(size::TOOL + t.space.xs)
        .pl(t.space.md + indent)
        .pr(t.space.md)
        .gap(t.space.xs)
        .center_y()
        .child(name)
        .child(el().grow(size::FILL))
        .child(count)
}

fn name(key: &str, says: &str, lit: bool, t: &Theme) -> El {
    text(says.to_owned()).key(key).shrink().truncate().font(t.font.control_strong).color(t.p.muted_on(lit))
}

fn repo_indent(s: &TodosState, t: &Theme) -> f32 {
    if matches!(s.scope(), TodoScope::All) { t.space.md } else { size::ZERO }
}

fn head(s: &TodosState, at: usize, says: &str, count: usize, indent: f32, t: &Theme) -> El {
    let line = heading(name("section-name", says, false, t), total(count, t).color(t.p.muted), indent, t);
    col().key("head").w_full().px(t.space.sm).pt(over(s, at, t)).child(line)
}

fn fold(s: &TodosState, at: usize, of: &Fold, says: &str, count: usize, open: bool, t: &Theme) -> El {
    let lit = matches!(s.list.cursor(), Some(Stop::Fold(f)) if f == of);
    let space = matches!(of, Fold::Space(_));
    let ink = if space { t.p.text } else { t.p.muted_on(lit) };
    let (key, title, indent) = if space {
        let title = text(says.to_owned()).key("section-name").shrink().truncate().font(t.font.item_strong).color(ink);
        ("space-head", title, size::ZERO)
    } else {
        ("fold", name("name", says, lit, t), repo_indent(s, t))
    };
    let chevron = glyph(if open { &CHEVRON_DOWN } else { &CHEVRON_RIGHT }, size::META_ICON).color(ink);
    let named = row().shrink().min_w(size::ZERO).gap(t.space.xs).center_y().child(title).child(chevron);
    let line = heading(named, total(count, t).color(ink), indent, t);
    let pressed = of.clone();
    let line = button(line.key(key).label(format!("{says}, {count} open")).expanded(open).radius(radii::MEDIUM))
        .hover_fill(t.p.hover)
        .on_press(move |w: &mut WindowShell| w.todos_mut().toggle_fold(&pressed));
    let line = if lit { line.fill(t.p.picked) } else { line };
    let block = col().w_full().px(t.space.sm);
    if space {
        let rule = (at > 0).then(|| col().w_full().px(t.space.md).py(t.space.sm).child(hairline(t).key("space-rule")));
        block.children(rule).child(line)
    } else {
        block.pt(over(s, at, t)).child(line)
    }
}

/// How deep a sub-todo's row still steps in: any deeper stands with these, and names its parent.
const DEEPEST: usize = 3;

/// How far each level steps in: a ring and the room after it.
fn step(t: &Theme) -> f32 {
    size::CHECKBOX + t.space.sm
}

/// A line down from each parent's ring past the rows under it.
fn guides(depth: usize, t: &Theme) -> impl Iterator<Item = El> {
    let (first, step, ink) = (t.todo_edge() + (size::CHECKBOX - size::BORDER) / 2.0, step(t), t.p.border);
    (0..depth).map(move |at| {
        let place = Some(first + at as f32 * step);
        el().key(format!("guide-{at}")).pin(place, Some(size::ZERO), None, Some(size::ZERO)).w(size::BORDER).fill(ink)
    })
}

/// `2/5 ⌄` at the end of a parent's first line, which folds what is under it; the count alone where the list has none of
/// that. A finished parent counts what keeps it here.
fn unfold(s: &TodosState, leaf: &Leaf, item: &TodoItem, lit: bool, t: &Theme) -> Option<El> {
    let progress = s.tree().progress(&item.id).filter(|_| !s.done_tab())?;
    let ink = t.p.muted_on(lit);
    let (says, label) = if item.done_at_ms.is_some() {
        let open = s.tree().open_below(&item.id);
        (open.to_string(), format!("{open} still open under it"))
    } else {
        (progress.text(), format!("{} of {} sub-todos done", progress.done, progress.of))
    };
    let count = text(says).key("subs").font(t.font.t.tabular).color(ink);
    let shape = row().key("unfold").h(t.font.dialog_title.line_px()).pl(t.space.xs).gap(t.space.xxs).center_y().radius(radii::CONTROL);
    let Some(open) = leaf.open else {
        // Its count stays in the column the others' are in.
        return Some(shape.help(label).child(count).child(el().w(size::META_ICON)));
    };
    let id = item.id.clone();
    let does = if open { "Fold (←)" } else { "Unfold (→)" };
    let chevron = glyph(if open { &CHEVRON_DOWN } else { &CHEVRON_RIGHT }, size::META_ICON).color(ink);
    let shape = button(shape.label(format!("{does}: {label}")).help(label)).preserve_focus_on_press(true).hover_fill(t.p.highlight);
    Some(shape.on_press(move |w: &mut WindowShell| w.todos_mut().toggle_todo(&id)).child(count).child(chevron))
}

fn todo(s: &TodosState, at: usize, leaf: &Leaf, item: &TodoItem, t: &Theme) -> El {
    let done = item.done_at_ms;
    // On the Open tab it is there for what is open under it.
    let ticked = done.is_some() && !s.done_tab();
    let selected = s.list.index() == Some(at);
    let font = t.font.dialog_title;
    let held = claim_says(item, s.projects(), |id| s.session(id), s.sessions_listed()).filter(|_| done.is_none());
    let id = item.id.clone();
    let ring = if s.done_tab() {
        row::ticked(font, t)
    } else {
        let at = Ring::of(item, held.as_ref().and_then(|c| c.status));
        row::tick(&item.id, &item.title, font, at, move |w| w.todos_mut().finish(&id), t)
    };
    let ink = if ticked || leaf.lead { t.p.muted_on(selected) } else { t.p.text };
    let title = text(item.title.clone()).key("title").font(font).color(ink);
    let title = if done.is_some() { title.truncate() } else { title.max_lines(2).wrap_anywhere() };
    let title = title.grow(size::FILL).min_w(size::ZERO);
    let ink = t.p.muted_on(selected);
    let when = done.filter(|_| !ticked).map(|at| text(clock(at, &|at| s.offset(at))).key("when").font(t.font.t.tabular).color(ink));
    let mark = |key: &str, says: &str, ink| el().key(key).label(says).size(size::ROW_DOT, size::ROW_DOT).radius(radii::PILL).fill(ink);
    let mark = if s.has_drafts_on(&item.id) {
        Some(mark("unsaved", "Has unsaved text", t.p.warning))
    } else {
        s.list.is_marked(&item.id).then(|| mark("changed", "Changed since the list was sorted", t.p.accent))
    };
    let title = row().w_full().gap(t.space.sm).center_y().child(title).children(when).children(mark);
    let who = match done {
        Some(_) => Some(row::by(&actor(item.done_by.as_ref(), s.projects(), |id| s.session(id)), selected, t.font.detail, t)),
        // The session's name is the page's to say: here it would push the other facts off the line.
        None => held.map(|c| ClaimSays { session: None, ..c }).map(|c| row::claim(&c, false, Tone::Muted, selected, t.font.detail, t)),
    };
    let waits_for = item.unmet_blockers.first().and_then(|id| s.item(id)).map(|b| b.title.clone());
    // Under its parent, and no deeper than the rows step in, its place says whose it is.
    let nested = leaf.depth > 0 && leaf.depth <= DEEPEST;
    let parent = s.parent_of(item).filter(|_| !nested).map(|p| row::under(p, selected, t));
    let facts = if ticked { None } else { row::facts(item, [parent, who], waits_for, selected, t) };
    let depth = leaf.depth.min(DEEPEST);
    let (id, again) = (item.id.clone(), leaf.again);
    let line = row::laid(ring, title, facts, unfold(s, leaf, item, selected, t), t)
        .key("line")
        .role("option")
        .label(item.title.clone())
        .checked(selected)
        .pl(t.space.md + depth as f32 * step(t))
        .pr(t.space.md)
        .py(t.space.sm)
        .radius(radii::MEDIUM)
        .on_press(move |w: &mut WindowShell, tx: &mut Tx| {
            w.todos_mut().open_row(&id, again);
            tx.blur();
        });
    let line = if selected { line.fill(t.p.picked) } else { line.hover_fill(t.p.hover) };
    col().w_full().px(t.space.sm).child(line).children(guides(depth, t))
}

/// What the list says in place of rows.
fn empty(s: &TodosState, t: &Theme) -> El {
    let filtered = !s.search.text.trim().is_empty() || !s.tag_filter().is_empty() || s.when() != Default::default();
    let (says, hint) = match (s.loaded(), filtered, s.done_tab()) {
        (false, ..) => ("Reading the todos…", None),
        (true, true, _) => ("Nothing matches", None),
        (true, false, true) => ("Nothing finished here yet", None),
        (true, false, false) => ("Nothing open here", Some("N to add one")),
    };
    let hint = hint.map(|hint| text(hint).key("empty-hint").font(t.font.control).color(t.p.muted));
    col()
        .key("todos-empty")
        .w_full()
        .grow(size::FILL)
        .min_h(size::ZERO)
        .center()
        .gap(t.space.sm)
        .child(glyph(&CIRCLE_CHECK, size::EMPTY_ICON).color(t.p.dim))
        .child(text(says).key("empty-title").font(t.font.name).color(t.p.muted))
        .children(hint)
}

/// The most lines a failure takes from the list before its tooltip says the rest.
const FAILURE_LINES: usize = 3;

/// The height of the pill's one line and what is round it.
fn pill_h(t: &Theme) -> f32 {
    size::TOOL + 2.0 * t.space.xs
}

/// `✓ Done: … Undo ⌘Z` in a strip of its own at the pane's foot, so nothing is drawn or pressed under it: the last act ⌘Z
/// takes back, or why one failed.
pub(super) fn pill(s: &TodosState, t: &Theme) -> Option<El> {
    let band = s.pill()?;
    let mark = if band.failed { glyph(&TRIANGLE_ALERT, size::CHECKBOX).color(t.p.warning) } else { row::done_mark(t) };
    // `Done:` leads quietly; the todo's name after it does not.
    let lead = if band.failed { 0 } else { band.says.find(": ").map_or(0, |at| at + 1) };
    let says = rich(band.says.clone(), vec![Span::new(0, lead).color(t.p.muted)])
        .key("todos-band")
        .role("status")
        .grow(size::FILL)
        .min_w(size::ZERO)
        .font(t.font.control)
        .color(t.p.text);
    let says = if band.failed { says.wrap_anywhere().max_lines(FAILURE_LINES) } else { says.truncate() };
    let says = says.help_when_truncated(band.says.clone());
    let undo = band.undo.then(|| {
        button(row().key("todos-undo").label("Undo (⌘Z)").h(size::TOOL).px(t.space.md).gap(t.space.xs + t.space.xxs).center_y())
            .radius(radii::PILL)
            .fill(t.p.highlight)
            .hover_fill(t.p.border)
            .preserve_focus_on_press(true)
            .on_press(|w: &mut WindowShell| w.todos_mut().undo())
            .child(text("Undo").font(t.font.control_strong).color(t.p.text))
            .child(text("⌘Z").font(t.font.control).color(t.p.highlight_muted))
    });
    let pill = row()
        .key("todos-pill")
        .grow(size::FILL)
        .shrink()
        .min_w(size::ZERO)
        .max_w(t.em(ems::SETTINGS))
        .min_h(pill_h(t))
        .pl(t.space.md)
        .pr(if undo.is_some() { t.space.xs } else { t.space.md })
        .py(t.space.xs)
        .gap(t.space.sm)
        .center_y()
        .radius(pill_h(t) / 2.0)
        .fill(t.p.raised)
        .border(size::BORDER, t.p.border)
        .child(mark)
        .child(says)
        .children(undo);
    let strip = row().key("todos-pill-place").w_full().shrink_by(size::ZERO).px(t.space.md).pt(t.space.xs).pb(t.space.md);
    Some(strip.justify_center().child(pill))
}
