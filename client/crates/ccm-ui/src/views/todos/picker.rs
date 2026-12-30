//! The scope picker under the control it picks for: the Session window's project selector with todo counts on its rows.

use crate::WindowShell;
use rune::{Align, El, Side, Tx, col, el, row, text};

use super::super::parts::{button, drawn_menu, field, glyph, hairline, hard_scrolling};
use super::super::sessions::{alias_hit, check, inset, key_hints, lead, picker_label, pill, row_button, section_head};
use crate::list::registry::{PickerRow, capitalized};
use crate::state::TodosState;
use crate::state::menus::item_key;
use crate::state::todos::{Picker, Purpose};
use crate::tokens::glyphs::chat::CHEVRON_DOWN;
use crate::tokens::glyphs::{ARCHIVE, CHEVRON_RIGHT};
use crate::tokens::{Theme, ems, size};

const LEGEND: [(&str, &str); 5] = [("↑↓", "move"), ("↵", "pick"), ("⇥", "space"), ("⌘⇧A", "archived"), ("esc", "close")];
const PLACE_LEGEND: [(&str, &str); 4] = [("↑↓", "move"), ("↵", "pick"), ("⇥", "space"), ("esc", "close")];

pub(super) fn picker(s: &TodosState, picker: &Picker, t: &Theme) -> El {
    let (anchor, label) = match &picker.purpose {
        Purpose::View => ("todos-scope", "What this window lists"),
        Purpose::Move(_) => ("todo-scope", "Move to"),
        Purpose::File => ("new-scope", "Add it to"),
    };
    let rows = s.picker_rows();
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
        list.push(line(picker, at, r, t));
    }
    if rows.is_empty() {
        let says = text("Nothing matches").key("menu-empty").font(t.font.detail).color(t.p.muted);
        list.push(row().w_full().px(t.space.md).py(t.space.xs + t.space.xxs).child(says));
    }
    let list = hard_scrolling(col().key("menu-items").w_full().shrink().min_h(size::ZERO).children(list), t);
    let viewing = picker.purpose == Purpose::View;
    let legend: &[(&str, &str)] = if viewing { &LEGEND } else { &PLACE_LEGEND };
    let foot = row().w_full().px(t.space.md).pt(t.space.xs + t.space.xxs).pb(t.space.xxs).child(key_hints("scope-legend", legend, t));
    let surface = col()
        .key("scope-picker")
        .role("menu")
        .label(label)
        .anchored_fit(anchor, Side::Bottom, Align::Start, size::MENU_GAP)
        .w(size::MENU_MAX_W);
    drawn_menu(surface, |w| w.todos_mut().close_picker(), t)
        .on_key_preview(WindowShell::preview)
        .child(pills(s, picker, viewing, t))
        .child(query(picker, t))
        .child(list.max_h(t.em(ems::PICKER_LIST)))
        .child(hairline(t))
        .child(foot)
}

fn pills(s: &TodosState, picker: &Picker, viewing: bool, t: &Theme) -> El {
    let spaces = std::iter::once(None).chain(s.projects().spaces.iter().map(|p| Some(p.name.clone())));
    let spaces = spaces.map(|space| {
        let label = space.as_deref().map_or_else(|| "All".to_owned(), capitalized);
        let key = format!("space-{}", space.as_deref().unwrap_or("all"));
        pill(&key, &label, None, picker.space == space, t).on_press(move |w: &mut WindowShell| w.todos_mut().browse_space(space.clone()))
    });
    let archived = viewing.then(|| {
        pill("projects-archived", "Archived", Some(&ARCHIVE), picker.archived, t)
            .label("Show archived work")
            .help("Show archived work (⌘⇧A)")
            .on_press(|w: &mut WindowShell| w.todos_mut().toggle_archived())
    });
    let left = row().key("space-pills").grow(size::FILL).min_w(size::ZERO).flex_wrap().gap(t.space.xs).children(spaces);
    row().w_full().px(t.space.sm).pt(t.space.sm - t.space.xs).pb(t.space.sm).gap(t.space.sm).child(left).children(archived)
}

fn query(picker: &Picker, t: &Theme) -> El {
    let says = "Find by name, alias or path…";
    let input = field(&picker.query, t.font.control, "scope-query", says, says, t)
        .w_full()
        .on_edit(|w: &mut WindowShell| w.todos_mut().picker_query())
        .on_input_change(|w: &mut WindowShell, _tx: &mut Tx| w.todos_mut().picker_typed());
    col().w_full().child(col().w_full().px(t.space.sm).pb(t.space.sm).child(input)).child(hairline(t))
}

fn line(picker: &Picker, at: usize, r: &PickerRow, t: &Theme) -> El {
    let lit = at == picker.cursor;
    let (pressed, folded) = (r.clone(), r.clone());
    let says = r.label.text();
    let fold = r.open.map(|open| {
        let name = if open { format!("Hide what is under {says}") } else { format!("Show what is under {says}") };
        let chevron = glyph(if open { &CHEVRON_DOWN } else { &CHEVRON_RIGHT }, size::META_ICON).color(t.p.muted_on(lit));
        row_button(format!("project-fold-{at}"), name, t)
            .on_press(move |w: &mut WindowShell| w.todos_mut().fold_picker(&folded))
            .child(chevron)
    });
    // A row with nothing in it stays quiet; what was archived says when.
    let count = r.count.clone().filter(|c| !c.starts_with("no ")).or_else(|| r.when.clone());
    let count = count.map(|says| text(says).key("detail").font(t.font.caption).color(t.p.muted_on(lit)));
    let content = row()
        .key("content")
        .grow(size::FILL)
        .min_w(size::ZERO)
        .pl(inset(r, t))
        .py(t.space.xs + t.space.xxs)
        .gap(t.space.sm)
        .center_y()
        .child(picker_label(r, lit, t))
        .children(r.checked.then(|| check(true, t).key("check")))
        .children(r.alias.as_ref().map(|alias| alias_hit(&picker.query.text, alias, lit, t)))
        .child(el().key("spacer").grow(size::FILL))
        .children(count);
    let line = button(row().key(item_key(at)).label(says).w_full().px(t.space.md).gap(t.space.sm))
        .role("menuitemcheckbox")
        .checked(r.checked)
        .hover_fill(t.p.hover)
        .on_press(move |w: &mut WindowShell| w.todos_mut().pick_row(&pressed))
        .child(lead(r, t))
        .child(content);
    let left = t.space.md - (size::MORE - size::META_ICON) / 2.0;
    let line =
        line.children(fold.map(|fold| col().key("fold").pin(Some(left), Some(size::ZERO), None, Some(size::ZERO)).center().child(fold)));
    if lit { line.fill(t.p.highlight) } else { line }
}
