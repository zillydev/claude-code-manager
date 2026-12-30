//! The project selector over a registry: the pills that browse a space and the archived toggle, the query, then the
//! rows (a repo's workspaces under it on a guide line, the pick's check after its label, each row's time giving way to
//! its ⋯ under the pointer or while an edit is open on it), and the footer with the keys, what is being or was just
//! archived, or what an edit left to say. Edits in place are `picker_edit`'s.

use crate::WindowShell;
use rune::{Align, El, Icon, Side, Span, Tx, col, el, row, text};

use super::super::parts::{PREFIX_GIVES_WAY, button, dot, giving_way, glyph, hairline, hard_scrolling, menu_surface, short};
use super::menu::{check, key_hints, search, section_head};
use super::picker_edit;
use crate::list::registry::{BETWEEN, PickerRow, RowKind, capitalized};
use crate::state::menus::{FILTER_ROW, item_key};
use crate::state::projects::{Inline, Refusal, Report, entry_key, on_picker_key};
use crate::state::{Menu, State};
use crate::tokens::glyphs::chat::CHEVRON_DOWN;
use crate::tokens::glyphs::{ARCHIVE, CHEVRON_RIGHT, MORE, Status};
use crate::tokens::{Theme, ems, opacity, radii, size};

const PLACEHOLDER: &str = "Find by name, alias or path…";
/// The default legend under the rows.
const LEGEND: [(&str, &str); 6] = [("↑↓", "move"), ("↵", "pick"), ("⇥", "space"), ("⌘K", "actions"), ("⌘⇧A", "archived"), ("esc", "close")];
const RENAME_LEGEND: [(&str, &str); 2] = [("↵", "save"), ("esc", "cancel")];
const ALIASES_LEGEND: [(&str, &str); 3] = [("↵", "add"), ("⌫", "remove the last"), ("esc", "done")];
const KINDS_LEGEND: [(&str, &str); 3] = [("↑↓", "move"), ("↵", "change"), ("esc", "cancel")];
const TODOS_LEGEND: [(&str, &str); 6] = [("↑↓", "todo"), ("x", "done"), ("m", "move"), ("c", "release"), ("⇥", "buttons"), ("esc", "back")];
const CLEARED_LEGEND: [(&str, &str); 4] = [("⌘Z", "undo"), ("⇥", "buttons"), ("↵", "archive now"), ("esc", "back")];
const BLOCKED_LEGEND: [(&str, &str); 3] = [("↵", "choose"), ("⇥", "switch"), ("esc", "back")];
const UNSAFE_LEGEND: [(&str, &str); 1] = [("↵", "back")];

/// A row's ⋯, which its menu hangs under.
pub(super) fn more_key(at: usize) -> String {
    format!("project-more-{at}")
}

pub(super) fn picker(s: &State, menu: Menu, t: &Theme) -> El {
    let rows = s.picker_rows();
    let edited = s.inline_row(&rows);
    let mut list = Vec::with_capacity(rows.len());
    for (at, r) in rows.iter().enumerate() {
        let above = at.checked_sub(1).map(|i| &rows[i]);
        match &r.section {
            Some(section) if above.is_none_or(|a| a.section.as_ref() != Some(section)) => list.push(section_head(at, section, t)),
            None if above.is_some_and(|a| a.section.is_some()) => {
                list.push(col().key(format!("menu-rule-{at}")).w_full().pt(t.space.xs).child(hairline(t)));
            }
            _ => {}
        }
        list.push(entry(s, at, r, edited == Some(at), t));
    }
    if rows.is_empty() {
        let says = text("Nothing matches").key("menu-empty").font(t.font.detail).color(t.p.muted);
        list.push(row().w_full().px(t.space.md).py(t.space.xs + t.space.xxs).child(says));
    }
    let list = hard_scrolling(col().key("menu-items").w_full().shrink().min_h(size::ZERO).children(list), t);
    let surface = col()
        .key("menu")
        .role("menu")
        .label(menu.label())
        .anchored_fit(if menu.spans_row() { FILTER_ROW } else { menu.anchor() }, Side::Bottom, Align::Start, size::MENU_GAP)
        .w(size::MENU_MAX_W);
    menu_surface(surface, t)
        .on_key_preview(|w: &mut WindowShell, ev, tx| on_picker_key(w.session_mut(), ev, tx))
        .child(pills(s, t))
        .child(search(s, PLACEHOLDER, t.space.sm, t))
        .child(list.max_h(t.em(ems::PICKER_LIST)))
        .child(hairline(t))
        .child(footer(s, t))
}

/// The open ⋯'s menu, over the popover: inside its list, the list's clip would take the presses past its edge.
pub(in crate::views) fn project_actions(s: &State, t: &Theme) -> Option<El> {
    let (id, inline) = s.menu.picker.inline.as_ref()?;
    let at = s.inline_row(&s.picker_rows())?;
    match inline {
        Inline::Menu { cursor } => Some(picker_edit::menu(s, id, more_key(at), *cursor, t)),
        Inline::Kinds { cursor } => Some(picker_edit::kinds(s, id, more_key(at), *cursor, t)),
        Inline::Repos { cursor } => Some(picker_edit::repos(s, id, more_key(at), *cursor, t)),
        _ => None,
    }
}

/// All and each space at the left, which browse it on a press and filter by it on two; the archived toggle at the right.
fn pills(s: &State, t: &Theme) -> El {
    let browsed = &s.menu.picker.space;
    let spaces = std::iter::once(None).chain(s.data().projects.spaces.iter().map(|p| Some(p.name.clone())));
    let spaces = spaces.map(|space| {
        let label = space.as_deref().map_or_else(|| "All".to_owned(), capitalized);
        let key = format!("space-{}", space.as_deref().unwrap_or("all"));
        let (one, two) = (space.clone(), space.clone());
        pill(&key, &label, None, *browsed == space, t)
            .on_press(move |s: &mut WindowShell| s.session_mut().browse_space(one.clone()))
            .on_double_press(move |s: &mut WindowShell, tx: &mut Tx| s.session_mut().pick_space(two.clone(), tx))
    });
    let archived = pill("projects-archived", "Archived", Some(&ARCHIVE), s.menu.picker.archived, t)
        .label("Show archived work")
        .help("Show archived work (⌘⇧A)")
        .on_press(|w: &mut WindowShell| w.session_mut().toggle_archived_projects());
    let left = row().key("space-pills").grow(size::FILL).min_w(size::ZERO).flex_wrap().gap(t.space.xs).children(spaces);
    // The surface already pads its top by `xs`, which makes the rest of the `sm` inset the search box has.
    row().w_full().px(t.space.sm).pt(t.space.sm - t.space.xs).pb(t.space.sm).gap(t.space.sm).child(left).child(archived)
}

pub(in crate::views) fn pill(key: &str, label: &str, icon: Option<&'static Icon>, on: bool, t: &Theme) -> El {
    let (edge, ink) = if on { (t.p.accent, t.p.accent) } else { (t.p.border, t.p.text) };
    let shape = row()
        .key(key)
        .label(label)
        .px(t.space.sm)
        .py(t.space.xxs)
        .gap(t.space.xs)
        .center_y()
        .radius(radii::PILL)
        .border(size::BORDER, edge);
    let shape = if on { shape.fill(t.p.picked) } else { shape };
    let icon = icon.map(|i| glyph(i, size::META_ICON).color(ink));
    button(shape.checked(on))
        .hover_fill(t.p.hover)
        .children(icon)
        .child(text(label.to_owned()).key("value").font(t.font.control).color(ink))
}

/// A row with whatever edit is open on it: the field in its place, or the chips or the refusal under it.
fn entry(s: &State, at: usize, r: &PickerRow, edited: bool, t: &Theme) -> El {
    let inline = r.project.as_deref().filter(|_| edited).and_then(|id| Some((id, s.inline_on(id)?)));
    let line = || line(s, at, r, edited, t);
    let entry = col().key(entry_key(at)).w_full();
    match inline {
        Some((id, Inline::Rename { refused })) => entry.child(beside_guide(r, picker_edit::rename(s, id, refused.as_deref(), t), t)),
        Some((id, Inline::Aliases { refused })) => {
            let under = picker_edit::aliases(s, id, refused.as_deref(), t);
            entry.child(line()).child(beside_guide(r, under, t))
        }
        Some((id, Inline::Refused { why, force })) => entry.child(line()).child(picker_edit::refused(s, id, why, *force, t)),
        Some((id, Inline::Unsafe { copies })) => entry.child(line()).child(picker_edit::unsafe_copies(s, id, copies, t)),
        Some((_, Inline::Working { sessions })) => entry.child(line()).child(picker_edit::working(sessions, t)),
        Some((_, Inline::Menu { .. } | Inline::Kinds { .. } | Inline::Repos { .. })) | None => entry.child(line()),
    }
}

/// `under` in the label's column, the guide line of a row under a repo running on beside it.
fn beside_guide(r: &PickerRow, under: El, t: &Theme) -> El {
    row().w_full().px(t.space.md).gap(t.space.sm).child(lead(r, t)).child(under.grow(size::FILL).min_w(size::ZERO).pl(inset(r, t)))
}

/// How far a label stands past the lead column: one step under a repo, flush otherwise.
pub(in crate::views) fn inset(r: &PickerRow, t: &Theme) -> f32 {
    if r.child { t.space.sm } else { size::ZERO }
}

/// The column left of the label: a guide line down the rows under another, else empty.
pub(in crate::views) fn lead(r: &PickerRow, t: &Theme) -> El {
    let slot = col().key("lead").w(size::META_ICON).self_stretch().items_center();
    if r.child { slot.child(el().w(size::BORDER).grow(size::FILL).fill(t.p.border)) } else { slot }
}

fn line(s: &State, at: usize, r: &PickerRow, edited: bool, t: &Theme) -> El {
    let lit = at == s.menu.cursor;
    let (pressed, folded) = (r.clone(), r.clone());
    let says = r.label.text();
    let fold = r.open.map(|open| {
        let name = if open { format!("Hide what is under {says}") } else { format!("Show what is under {says}") };
        row_button(format!("project-fold-{at}"), name, t)
            .on_press(move |s: &mut WindowShell| s.session_mut().fold_row(&folded))
            .child(glyph(if open { &CHEVRON_DOWN } else { &CHEVRON_RIGHT }, size::META_ICON).color(t.p.muted_on(lit)))
    });
    let content = row()
        .key("content")
        .grow(size::FILL)
        .min_w(size::ZERO)
        .pl(inset(r, t))
        .py(t.space.xs + t.space.xxs)
        .gap(t.space.sm)
        .center_y()
        .child(label(r, lit, t))
        .children(r.checked.then(|| check(true, t).key("check")))
        .children(r.alias.as_ref().map(|alias| alias_hit(&s.menu.query.text, alias, lit, t)))
        .child(el().key("spacer").grow(size::FILL))
        .children(tail(s, r, lit, edited, t));
    let line = button(row().key(item_key(at)).label(says).w_full().px(t.space.md).gap(t.space.sm))
        .role("menuitemcheckbox")
        .checked(r.checked)
        .hover_group()
        .hover_fill(t.p.hover)
        .on_press(move |s: &mut WindowShell, tx: &mut Tx| s.session_mut().pick_row(&pressed, tx))
        .child(lead(r, t))
        .child(content);
    // Both buttons lie over the row, so they take no height from it: the chevron centred on the lead column, the ⋯ where
    // a hovered row has its time.
    let over = |key: &str, left, right, button: El| {
        col().key(key.to_owned()).pin(left, Some(size::ZERO), right, Some(size::ZERO)).center().child(button)
    };
    let line = line.children(fold.map(|fold| over("fold", Some(t.space.md - (size::MORE - size::META_ICON) / 2.0), None, fold)));
    let line = line.children(r.project.as_ref().map(|id| {
        let more = more(at, id, edited, t);
        over("more", None, Some(t.space.md), if edited { more } else { more.group_opacity(opacity::HIDDEN, opacity::SHOWN) })
    }));
    if lit { line.fill(t.p.highlight) } else { line }
}

/// The name on one line, italic while untitled, what the query matched bold, after where a search says it is.
pub(in crate::views) fn label(r: &PickerRow, lit: bool, t: &Theme) -> El {
    let says = r.label.name.clone();
    let muted = t.p.muted_on(lit);
    let quiet = r.archived || r.idle || matches!(r.kind, RowKind::Other | RowKind::MoreRepos | RowKind::Folder | RowKind::Matches);
    let mut spans = Vec::new();
    if r.label.untitled {
        spans.push(Span::new(0, says.len()).italic());
    }
    spans.extend(r.hit.as_ref().map(|hit| Span::new(hit.start, hit.end).bold()));
    let font = if r.kind == RowKind::Folder { t.font.mono_detail } else { t.font.detail };
    let name = text(says).spans(spans).key("label").shrink().truncate().font(font).color(if quiet { muted } else { t.p.text });
    let Some(prefix) = &r.label.prefix else { return name };
    let before = giving_way(text(format!("{prefix} ·")), prefix, t).key("label-prefix").font(font).color(muted);
    let before = if short(prefix) { before } else { before.shrink_by(PREFIX_GIVES_WAY) };
    row().key("placed").shrink().min_w(size::ZERO).gap(t.space.xs).center_y().child(before).child(name)
}

/// `alias proj-todo`, what it matched bold.
pub(in crate::views) fn alias_hit(query: &str, alias: &str, lit: bool, t: &Theme) -> El {
    let lead = "alias ";
    let query = query.trim().to_lowercase();
    let hit = alias.to_lowercase().find(&query).filter(|_| alias.is_ascii()).map(|at| {
        let from = lead.len() + at;
        Span::new(from, from + query.len()).bold().color(t.p.text)
    });
    let says = text(format!("{lead}{alias}")).spans(hit.into_iter().collect::<Vec<_>>()).key("alias");
    says.shrink().truncate().min_w(t.min_text_w()).font(t.font.caption).color(t.p.muted_on(lit))
}

/// What ends a row: the dot of what runs there, its count and its time; a row being edited leaves its ⋯ the room.
fn tail(s: &State, r: &PickerRow, lit: bool, edited: bool, t: &Theme) -> Vec<El> {
    if edited && r.project.is_some() {
        return vec![el().w(size::MORE)];
    }
    let muted = t.p.muted_on(lit);
    let says = match (&r.count, &r.when) {
        (Some(count), Some(when)) => format!("{count}{BETWEEN}{when}"),
        (Some(one), None) | (None, Some(one)) => one.clone(),
        (None, None) => return Vec::new(),
    };
    let filters = lit && r.kind == RowKind::All && r.pick.is_some() && !r.checked;
    let says = text(says).key("detail").font(t.font.caption).color(muted);
    let hint = filters.then(|| {
        text(if s.open_menu_kind() == Some(Menu::Place) { "↵ pick" } else { "↵ filter" })
            .key("filter-hint")
            .font(t.font.caption)
            .color(t.p.accent)
    });
    let times = row().key("times").gap(t.space.xs + t.space.xxs).center_y();
    let times = times.children(r.status.map(|status| dot(status, size::ROW_DOT, t))).child(says).children(hint);
    vec![if r.project.is_some() { times.group_opacity(opacity::SHOWN, opacity::HIDDEN) } else { times }]
}

/// A button over a row, which its own fill and edge tell from the row's under the pointer.
pub(in crate::views) fn row_button(key: String, label: String, t: &Theme) -> El {
    let shape = row().key(key).label(label).size(size::MORE, size::MORE).center().radius(radii::CONTROL);
    button(shape.border(size::BORDER, t.p.clear)).hover_fill(t.p.bg).hover_border(t.p.border)
}

fn more(at: usize, project: &str, open: bool, t: &Theme) -> El {
    let project = project.to_owned();
    let shape = row_button(more_key(at), "Actions (⌘K)".to_owned(), t);
    let shape = if open { shape.fill(t.p.bg).border(size::BORDER, t.p.border) } else { shape };
    shape
        .on_press(move |s: &mut WindowShell| s.session_mut().open_project_menu(&project))
        .child(glyph(&MORE, size::MORE_ICON).color(t.p.text))
}

/// What is under the rows: an archive under way, else what edits left to say and the project just archived with Undo, else
/// what the keys do.
fn footer(s: &State, t: &Theme) -> El {
    let foot = row().key("projects-footer").role("status").w_full().px(t.space.md).pt(t.space.xs + t.space.xxs).pb(t.space.xxs);
    let foot = foot.gap(t.space.sm).center_y();
    let picker = &s.menu.picker;
    if let Some(says) = s.moving_now() {
        return foot
            .child(dot(Status::Running, size::ROW_DOT, t))
            .child(text(says).key("project-moving").truncate().font(t.font.control).color(t.p.muted));
    }
    let report = picker.reports.all().map(|Report { failed, text: says }| {
        let ink = if failed { t.p.danger } else { t.p.warning };
        text(says).key("project-report").w_full().wrap_anywhere().font(t.font.caption).color(ink)
    });
    if let Some((project, name)) = &picker.undo {
        let lead = "Archived ";
        let says = text(format!("{lead}{name}")).spans([Span::new(lead.len(), lead.len() + name.len()).color(t.p.text)]);
        let project = project.clone();
        let undo = button(row().key("archive-undo").label(format!("Bring {name} back")).radius(radii::CONTROL).hover_fill(t.p.hover))
            .preserve_focus_on_press(true)
            .on_press(move |s: &mut WindowShell| s.session_mut().unarchive_project(&project))
            .child(text("Undo").font(t.font.control).color(t.p.accent));
        let line = row().w_full().gap(t.space.sm).center_y();
        let line = line
            .child(glyph(&ARCHIVE, size::META_ICON).color(t.p.muted))
            .child(says.key("archived-says").grow(size::FILL).min_w(size::ZERO).truncate().font(t.font.control).color(t.p.muted))
            .child(undo);
        return foot.child(col().w_full().gap(t.space.xs).children(report).child(line));
    }
    if let Some(report) = report {
        return foot.child(report);
    }
    if matches!(picker.inline, Some((_, Inline::Repos { .. }))) {
        // The list can hang over this line, so its keys are said in it.
        return foot.child(text(" ").font(t.font.caption));
    }
    let legend: &[(&str, &str)] = match picker.inline {
        Some((_, Inline::Rename { .. })) => &RENAME_LEGEND,
        Some((_, Inline::Aliases { .. })) => &ALIASES_LEGEND,
        Some((_, Inline::Kinds { .. })) => &KINDS_LEGEND,
        Some((_, Inline::Refused { why: Refusal::Todos(_), .. })) if s.card_cleared() => &CLEARED_LEGEND,
        Some((_, Inline::Refused { why: Refusal::Todos(_), .. })) => &TODOS_LEGEND,
        Some((_, Inline::Refused { .. })) => &BLOCKED_LEGEND,
        Some((_, Inline::Unsafe { .. } | Inline::Working { .. })) => &UNSAFE_LEGEND,
        _ => &LEGEND,
    };
    foot.child(key_hints("projects-legend", legend, t))
}
