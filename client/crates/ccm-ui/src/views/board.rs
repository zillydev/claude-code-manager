//! A workspace's todos to act on in place: the rows the session header's popover and the archive card share, and the
//! popover itself.

use crate::WindowShell;
use ccm_domain::backend::todos::TodoItem;
use rune::{El, Tx, col, el, row, text};

use super::details::hung;
use super::header::bordered;
use super::parts::{button, chip, glyph, hairline, input, menu_surface, padded_scrolling, tool};
use super::sessions::key_hints;
use super::todos::controls::{neutral, quiet};
use super::todos::row::{Ring, claim, facts, laid, plain_mark, tick, ticked, under};
use crate::list::registry::capitalized;
use crate::list::todos::{ClaimSays, claim_says, home_of, place, scope_name};
use crate::state::board::{Act, Board, BoardRow, On, RowState};
use crate::state::session_todos::{QUICK_ADD, TODOS_BUTTON, TODOS_POPOVER, TodosAt, on_todos_key, row_key};
use crate::state::{Named, State};
use crate::tokens::glyphs::{ARROW_UP_RIGHT, CHECK, CIRCLE_CHECK, PLUS, UNDO};
use crate::tokens::{Theme, Tone, ems, opacity, radii, size};

const TYPING: [(&str, &str); 4] = [("↵", "add"), ("⇥", "scope"), ("↓", "list"), ("esc", "close")];
const LISTED: [(&str, &str); 4] = [("x", "done"), ("c", "claim"), ("↵", "details"), ("esc", "close")];

/// The header's `Todos N`; dimmed for another machine's session.
pub(super) fn header_button(s: &State, t: &Theme) -> Option<El> {
    let at = s.todos_at()?;
    let count = s.todo_count();
    let says = if count > 0 { format!("Todos {count}") } else { "Todos".to_owned() };
    let help = match at {
        TodosAt::Workspace(_) => "This workspace’s todos (⇧⌘T)",
        TodosAt::Window(_) => "Open a Todos window here (⇧⌘T)",
        TodosAt::Remote => "Todos are kept on this Mac, so a session on another machine has none",
    };
    let b = bordered(TODOS_BUTTON, help, Some(&CIRCLE_CHECK), &says, s.todos_open(), t);
    if at == TodosAt::Remote {
        return Some(b.disabled(true).opacity(opacity::DISABLED));
    }
    Some(b.on_press(|w: &mut WindowShell, tx: &mut Tx| {
        w.session_mut().toggle_todos(tx);
    }))
}

pub(super) fn popover(s: &State, t: &Theme) -> Option<El> {
    let board = s.board().filter(|b| b.on == On::Popover)?;
    // The header names the workspace, so only what comes from elsewhere has a heading.
    let mut rows: Vec<El> = board.group(true).map(|r| popover_row(s, board, r, t)).collect();
    if board.group(false).next().is_some() {
        rows.push(head(false, None, t).px(t.space.sm).pt(t.space.md).pb(t.space.xs));
        rows.extend(board.group(false).map(|r| popover_row(s, board, r, t)));
    }
    if rows.is_empty() {
        let says = text("Nothing open for this workspace").key("board-empty").font(t.font.control).color(t.p.muted);
        rows.push(row().w_full().padding(t.space.sm).child(says));
    }
    let rows = col().key("board-rows").w_full().shrink().px(t.space.sm).py(t.space.xs).min_h(size::ZERO).children(rows);
    let list = padded_scrolling(rows, t);
    let foot = match &board.says {
        Some((says, failed)) => {
            text(says.clone()).key("board-says").role("status").w_full().wrap_anywhere().font(t.font.caption).color(if *failed {
                t.p.danger
            } else {
                t.p.muted
            })
        }
        None => key_hints("board-legend", &hints(s), t),
    };
    let foot = row().w_full().px(t.space.lg).pt(t.space.sm).pb(t.space.xs).child(foot);
    let surface = col().key(TODOS_POPOVER).role("dialog").label("Todos").w(size::MENU_MAX_W).shrink().min_h(size::ZERO);
    let surface = menu_surface(surface, t)
        .radius(radii::CARD)
        .on_key_preview(|w: &mut WindowShell, ev, tx| on_todos_key(w.session_mut(), ev, tx))
        .child(title(s, board, t))
        .children(quick_add(s, t))
        .child(hairline(t))
        .child(list.max_h(t.em(ems::PICKER_LIST)))
        .child(hairline(t))
        .child(foot);
    Some(hung("todos-hang", surface))
}

/// What the keys do where the keyboard is: in the field, or on the rows.
fn hints(s: &State) -> Vec<(&'static str, &'static str)> {
    let typing = s.quick_add().is_some_and(|e| e.focused);
    let on_repo = s.quick_repo().is_some();
    let of = if typing { TYPING } else { LISTED };
    of.into_iter().filter(|(key, _)| *key != "⇥" || on_repo).collect()
}

/// `Todos <workspace>`, and the way into a window of its own.
fn title(s: &State, board: &Board, t: &Theme) -> El {
    let name = s.data().projects.workspace(&board.workspace).map(|w| w.shown_name()).unwrap_or_default();
    let open = tool("board-window", "Open a Todos window on this workspace", &ARROW_UP_RIGHT, t)
        .help("Open a Todos window")
        .on_press(|w: &mut WindowShell| w.session_mut().open_todos_window(None));
    row()
        .w_full()
        .pl(t.space.lg)
        .pr(t.space.sm)
        .py(t.space.xs)
        .gap(t.space.sm)
        .center_y()
        .child(text("Todos").key("board-title").font(t.font.item_strong).color(t.p.text))
        .child(text(name).key("board-workspace").shrink().truncate().font(t.font.item).color(t.p.muted))
        .child(el().grow(size::FILL))
        .child(open)
}

/// The field, and at its right where what it files goes.
fn quick_add(s: &State, t: &Theme) -> Option<El> {
    let edit = s.quick_add()?;
    let field = input(edit, t.font.item, QUICK_ADD, "Add a todo", "Add a todo…", t)
        .placeholder("Add a todo…", t.p.muted)
        .single_line()
        .grow(size::FILL)
        .min_w(size::ZERO)
        .on_edit(|w: &mut WindowShell| w.session_mut().quick_add_mut())
        .on_submit(|w: &mut WindowShell, _tx: &mut Tx| w.session_mut().file_quick());
    let to = match s.quick_repo().filter(|_| s.quick_to_repo()) {
        Some(repo) => repo,
        None => "This workspace".to_owned(),
    };
    let shape = row().key("quick-place").label(format!("Adds to {to}")).h(size::MORE).px(t.space.xs).gap(t.space.xs).center_y();
    let shape = shape.radius(radii::CONTROL).max_w(size::PICKER_MAX_W);
    let says = text(to).key("value").shrink().truncate().font(t.font.control).color(t.p.muted);
    let place = if s.quick_repo().is_some() {
        button(shape)
            .help("Switch between this workspace and its repo (⇥)")
            .preserve_focus_on_press(true)
            .hover_fill(t.p.hover)
            .on_press(|w: &mut WindowShell| w.session_mut().switch_quick())
            .child(says)
            .child(text("⇥").key("tab").font(t.font.control).color(t.p.muted))
    } else {
        shape.child(says)
    };
    let mark = glyph(&PLUS, size::META_ICON).color(t.p.muted);
    let line = row().w_full().pl(t.space.sm).pr(t.space.xs).py(t.space.xxs).center_y().child(mark).child(field).child(place);
    let edge = if edit.focused { t.p.accent } else { t.p.border };
    let field = super::parts::boxed(line, t).radius(radii::MEDIUM).border(size::BORDER, edge);
    Some(col().w_full().px(t.space.md).pt(t.space.xs).pb(t.space.md).child(field))
}

/// A group's name, and what clears all of it at once.
pub(super) fn head(own: bool, all: Option<&str>, t: &Theme) -> El {
    let name = if own { "In this workspace" } else { "Claimed from elsewhere" };
    let says = text(name).key("section-name").grow(size::FILL).min_w(size::ZERO).truncate();
    let all = all.map(|all| {
        link(if own { "move-all" } else { "release-all" }, all, all, false, t)
            .on_press(move |w: &mut WindowShell| w.session_mut().board_all(own))
    });
    row().key(format!("group:{name}")).w_full().gap(t.space.sm).center_y().child(says.font(t.font.detail).color(t.p.muted)).children(all)
}

/// A word in the accent that acts where it stands, `lit` when its row is under the keys.
fn link(key: &str, label: &str, says: &str, lit: bool, t: &Theme) -> El {
    let ink = if lit { t.p.accent_soft } else { t.p.accent };
    button(row().key(key).label(label).radius(radii::CONTROL).hover_fill(t.p.hover))
        .preserve_focus_on_press(true)
        .child(text(says.to_owned()).font(t.font.detail).color(ink))
}

fn named(s: &State, id: &str) -> Option<Named> {
    let id = ccm_domain::SessionId::new(id).ok()?;
    let row = s.data().row(&id)?;
    Some(Named { name: s.data().name_of(&id), state: Some(s.data().activity_of(&id).map_or(row.state, |a| a.state)) })
}

/// Who works on `item`, then where it came from. Everything on a board is this workspace's, so its own name says
/// nothing; none when neither is worth saying.
fn claimed(s: &State, item: &TodoItem) -> Option<ClaimSays> {
    let session = item.claimed_by.as_ref()?.session.as_deref().and_then(|id| named(s, id));
    let says = claim_says(item, &s.data().projects, |_| session.as_ref(), s.data().versions.sessions > 0)?;
    let elsewhere = item.workspace.as_ref() != item.claimed_by.as_ref().map(|c| &c.workspace);
    let from = elsewhere.then(|| scope_name(&home_of(item), &s.data().projects));
    let holder = match (s.holds_claim(item), says.session, says.ended) {
        (true, ..) => Some("Claimed here".to_owned()),
        (false, Some(session), _) => Some(format!("Claimed by {session}")),
        (false, None, ended) => ended.map(capitalized),
    };
    let (workspace, session) = match (holder, from) {
        (Some(holder), from) => (holder, from),
        (None, from) => (from?, None),
    };
    Some(ClaimSays { workspace, session, status: says.status, ended: None, quiet: true })
}

/// An open row's ring, title and line, with `end` over its right while the pointer or the keys are on it.
fn open_row(s: &State, r: &BoardRow, lit: bool, end: El, t: &Theme) -> El {
    let font = t.font.item;
    let id = r.id.clone();
    let item = s.todo(&r.id);
    let says = item.and_then(|i| claimed(s, i));
    let at = item.map_or(Ring::Open, |i| Ring::of(i, says.as_ref().and_then(|c| c.status)));
    let ring = tick(&r.id, &r.title, font, at, move |w| w.session_mut().board_act(&id, Act::Tick), t);
    let title = text(r.title.clone()).key("todo-title").w_full().max_lines(2).wrap_anywhere().font(font).color(t.p.text);
    let who = says.map(|c| claim(&c, false, Tone::Muted, lit, t.font.detail, t));
    let waits_for = item.and_then(|i| i.unmet_blockers.first()).and_then(|id| s.todo(id)).map(|b| b.title.clone());
    let parent = item.and_then(|i| s.todo(i.parent.as_deref()?)).map(|p| under(p, lit, t));
    let facts = item.and_then(|i| facts(i, [parent, who], waits_for, lit, t));
    // The button takes no room from the title; its ground covers what it stands over.
    let end = row().key("row-act").pin(None, Some(t.space.xs), Some(t.space.xs), None).pl(t.space.sm).radius(radii::CONTROL).child(end);
    let end = if lit { end.fill(t.p.highlight) } else { end.fill(t.p.hover).group_opacity(opacity::HIDDEN, opacity::SHOWN) };
    let line = laid(ring, title, facts, None, t).px(t.space.sm).py(t.space.xs + t.space.xxs).radius(radii::MEDIUM).hover_group();
    let line = if lit { line.fill(t.p.highlight) } else { line.hover_fill(t.p.hover) };
    line.child(end)
}

/// A row dealt with, on one line: its mark, its title, what became of it, and Undo while that can be taken back; `lit`
/// under the keys, as an open one is.
pub(super) fn settled_row(r: &BoardRow, on: On, lit: bool, t: &Theme) -> Option<El> {
    let RowState::Settled { how, done, receipt } = &r.state else { return None };
    let font = t.font.item;
    // On the card the only mark with a colour is its heading's.
    let mark = match (*done, on) {
        (true, On::Popover) => ticked(font, t),
        (true, On::Card) => plain_mark(&CHECK, font, lit, t),
        (false, _) => plain_mark(&UNDO, font, lit, t),
    };
    let title = text(r.title.clone()).key("todo-title").shrink().truncate().font(font).color(t.p.text);
    let how = text(format!("· {how}")).key("how").font(t.font.detail).color(t.p.muted_on(lit));
    let id = r.id.clone();
    let undo = receipt.is_some().then(|| {
        link("undo", &format!("Undo: {}", r.title), "Undo", lit, t).on_press(move |w: &mut WindowShell| w.session_mut().board_undo(&id))
    });
    let says = row().grow(size::FILL).min_w(size::ZERO).gap(t.space.xs).center_y().child(title).child(how);
    let line = laid(mark, says, None, undo, t).px(t.space.sm).py(t.space.xs + t.space.xxs).radius(radii::MEDIUM);
    Some(if lit { line.fill(t.p.highlight) } else { line })
}

/// A row on the archive card, `lit` under the keys, `end` its own way off it.
pub(super) fn card_row(s: &State, r: &BoardRow, lit: bool, end: El, t: &Theme) -> El {
    let line = settled_row(r, On::Card, lit, t).unwrap_or_else(|| open_row(s, r, lit, end, t));
    // Its fill reaches past its ring, which stays in line with the group's heading.
    col().key(row_key(&r.id)).mx(-t.space.sm).child(line)
}

/// A row's one button, a step off the fill its row takes with it.
pub(super) fn end(id: &str, says: &str, label: &str, act: Act, t: &Theme) -> El {
    let id = id.to_owned();
    neutral("act", label, says, t)
        .fill(t.p.border)
        .h(size::MORE)
        .px(t.space.sm)
        .on_press(move |w: &mut WindowShell| w.session_mut().board_act(&id, act))
}

fn popover_row(s: &State, board: &Board, r: &BoardRow, t: &Theme) -> El {
    let outer = col().key(row_key(&r.id)).w_full();
    let lit = board.cursor.as_deref() == Some(r.id.as_str());
    if let Some(line) = settled_row(r, On::Popover, lit, t) {
        return outer.child(line);
    }
    let item = s.todo(&r.id);
    let (says, label, act) = match item.map(|i| (i.claimed_by.as_ref(), s.holds_claim(i))) {
        Some((Some(_), true)) => ("Release", "Release this session’s claim (C)", Act::Release),
        Some((Some(c), false)) if c.session.is_some() => ("Take over", "Take the claim over for this session (C)", Act::Claim),
        _ => ("Claim", "Claim for this session (C)", Act::Claim),
    };
    let id = r.id.clone();
    let line = open_row(s, r, lit, end(&r.id, says, label, act, t), t)
        .label(r.title.clone())
        .on_press(move |w: &mut WindowShell| w.session_mut().open_board_row(&id));
    let more = item.filter(|_| board.opened.as_deref() == Some(r.id.as_str())).map(|i| opened(s, r, i, t));
    outer.child(line).children(more)
}

/// A row opened in place: where it lives, some of its text, every tag, its last note, and the ways on.
fn opened(s: &State, r: &BoardRow, item: &TodoItem, t: &Theme) -> El {
    let lives = place(&item.space, item.repo.as_deref(), item.workspace.as_deref(), &s.data().projects);
    let line = |key: &str, says: String, lines: usize| {
        text(says).key(key).w_full().max_lines(lines).wrap_anywhere().font(t.font.detail).color(t.p.muted)
    };
    let body = item.body.as_ref().map(|b| line("board-body", b.clone(), 4));
    let note = item.notes.last().map(|n| line("board-note", format!("Note: {}", n.text), 2));
    let tags = (!item.tags.is_empty())
        .then(|| row().key("board-tags").w_full().flex_wrap().gap(t.space.xs).children(item.tags.iter().map(|tag| chip(tag, "", t))));
    let (id, home) = (r.id.clone(), s.todo_home_name(&s.board().map(|b| b.workspace.clone()).unwrap_or_default()));
    let moves = (r.own && r.state == RowState::Open).then(|| {
        let id = r.id.clone();
        quiet("board-move", &format!("Move it to {home} (M)"), &format!("Move to {home}"), Tone::Muted, t)
            .on_press(move |w: &mut WindowShell| w.session_mut().board_act(&id, Act::Move))
    });
    let open = neutral("board-open", "Open it in a Todos window", "Open ↗", t)
        .on_press(move |w: &mut WindowShell| w.session_mut().open_todos_window(Some(id.clone())));
    let acts = row().w_full().flex_wrap().gap(t.space.sm).child(open).children(moves);
    col()
        .key("board-opened")
        .w_full()
        .pl(t.space.sm + size::CHECKBOX + t.space.md - t.space.xxs)
        .pr(t.space.sm)
        .pb(t.space.sm)
        .gap(t.space.xs)
        .child(line("board-place", lives, 1))
        .children(body)
        .children(tags)
        .children(note)
        .child(acts)
}

/// The rows the archive card holds back.
pub(super) fn more(own: bool, hidden: usize, t: &Theme) -> El {
    button(row().key(if own { "more-own" } else { "more-claimed" }).label(format!("Show {hidden} more")).radius(radii::CONTROL))
        .preserve_focus_on_press(true)
        .hover_fill(t.p.hover)
        .on_press(move |w: &mut WindowShell| w.session_mut().show_whole(own))
        .child(el().w(size::CHECKBOX + t.space.md - t.space.xxs))
        .child(text(format!("+ {hidden} more")).font(t.font.detail).color(t.p.muted))
}
