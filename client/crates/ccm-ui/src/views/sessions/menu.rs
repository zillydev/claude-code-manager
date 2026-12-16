//! A drawn menu under its trigger, or spanning the filter row under it for the sidebar's menus: a search field for the
//! menus that filter as you type, the items (a check on picked ones, a swatch on a tag, the highlighted one filled; the
//! mode menu stacks each description under its name; a header over each section, a rule under the pinned pick and past
//! a section) in a list that scrolls past `max-h-64`, and the tag menu's archived toggle.
//! The surface is a focusable modal: a press outside closes it and its own key preview works ↑/↓/Return; presses inside
//! keep the field focused.

use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{Direction, El, Side, Tx, col, el, row, text};

use super::super::parts::{boxed, button, field, glyph, hairline, hard_scrolling, input, menu_surface};
use crate::state::menus::{FILTER_ROW, header_at, item_key, on_menu_key, rule_at};
use crate::state::{Menu, MenuItem, Pick, State};
use crate::tokens::glyphs::{CHECK, FOLDER};
use crate::tokens::layout::points;
use crate::tokens::{Theme, ems, radii, size};

/// A row's detail (a machine, a branch) shrinks to its floor this many times faster than its label, so the label stays whole longest.
const DETAIL_GIVES_WAY: f32 = 1000.0;

pub(in crate::views) fn menu(s: &State, menu: Menu, t: &Theme) -> El {
    let items = s.menu_items(menu);
    let mut rows = Vec::with_capacity(items.len());
    for (at, item) in items.iter().enumerate() {
        if let Some(name) = header_at(&items, at) {
            rows.push(section_head(at, name, t));
        } else if rule_at(&items, at) {
            rows.push(col().key(format!("menu-rule-{at}")).w_full().py(t.space.xs).child(hairline(t)));
        }
        rows.push(item_row(menu, at, item, at == s.menu.cursor, t));
    }
    // Clipped, not faded: a fade would veil most of a capped list's first or last row.
    let list = hard_scrolling(col().key("menu-items").w_full().shrink().min_h(size::ZERO).children(rows), t);
    let list = if menu.capped() { list.max_h(t.em(ems::MENU_LIST)) } else { list };
    let anchor = if menu.spans_row() { FILTER_ROW } else { menu.anchor() };
    let surface = col().key("menu").role("menu").label(menu.label()).anchored_fit(anchor, Side::Bottom, menu.align(), size::MENU_GAP);
    // The mode menu is a fixed `w-64`, its descriptions wrapping under the names.
    let surface = if menu.spans_row() {
        surface.w(filter_row_w(s, t))
    } else if menu == Menu::Mode {
        surface.w(t.em(ems::MODE_MENU))
    } else {
        surface.min_w(t.em(ems::MENU_MIN)).max_w(size::MENU_MAX_W)
    };
    let mut surface = menu_surface(surface, t).on_key_preview(on_menu_key);
    if menu == Menu::Browse {
        surface = surface.child(path_field(s, t));
    } else if let Some(placeholder) = menu.search() {
        surface = surface.child(search(s, placeholder, t));
    }
    if items.is_empty() {
        let empty = text("Nothing matches").key("menu-empty").font(t.font.detail).color(t.p.muted);
        surface = surface.child(row().w_full().px(t.space.md).py(t.space.xs + t.space.xxs).child(empty));
    }
    surface = surface.child(list);
    if menu == Menu::Browse {
        surface = surface.child(hairline(t)).child(browse_hints(s, t));
    }
    if menu == Menu::Tags {
        let on = s.menu.show_archived;
        let toggle = button(
            row()
                .key("menu-archived")
                .label("Show archived tags")
                .w_full()
                .px(t.space.md)
                .py(t.space.xs + t.space.xxs)
                .gap(t.space.sm)
                .center_y(),
        )
        .role("checkbox")
        .checked(on)
        .hover_fill(t.p.hover)
        .on_press(State::toggle_archived_tags)
        .child(check(on, t))
        .child(text("Show archived").font(t.font.detail).color(t.p.muted));
        surface = surface.child(hairline(t)).child(toggle);
    }
    surface
}

/// The filter row's width: the sidebar's, less the filter bar's padding either side.
fn filter_row_w(s: &State, t: &Theme) -> f32 {
    points(s.sidebar.width()) - 2.0 * t.space.sm
}

/// A section's name over its rows, ruled off from the rows above (`mt-1 border-t px-3 pt-1.5 pb-0.5 text-[10px]`); the
/// first row's needs no rule, as the search field's or the surface's edge sits right above it.
fn section_head(at: usize, name: &str, t: &Theme) -> El {
    let name = text(name.to_uppercase()).key("section-name").truncate().font(t.font.section).color(t.p.muted);
    let head = row().w_full().px(t.space.md).pt(t.space.xs + t.space.xxs).pb(t.space.xxs).child(name);
    let section = col().key(format!("menu-section-{at}")).w_full();
    if at == 0 { section.child(head) } else { section.pt(t.space.xs).child(hairline(t)).child(head) }
}

/// The browser's path on its machine, in mono, the machine named at the field's right.
fn path_field(s: &State, t: &Theme) -> El {
    let machine = s.menu.browsing.as_ref().map(|m| s.data().label_of(m)).unwrap_or_default();
    let input = input(&s.menu.query, t.font.mono_control, "menu-query", "Folder path", "~/path", t)
        .single_line()
        .grow(size::FILL)
        .min_w(size::ZERO)
        .on_edit(|s: &mut State| &mut s.menu.query)
        .on_input_change(|s: &mut State, _tx: &mut Tx| s.menu_query_changed())
        .on_focus_change(|s: &mut State, focused: bool, _tx: &mut Tx| s.focus_moved(KeyFocus::Other, focused));
    let says = text(machine).key("browse-machine").shrink().truncate().font(t.font.caption).color(t.p.muted);
    let line = boxed(row().w_full().pr(t.space.sm).gap(t.space.sm).center_y().child(input).child(says), t);
    let inset = t.space.xs + t.space.xxs;
    col().w_full().child(col().w_full().px(inset).pb(inset).child(line)).child(hairline(t))
}

/// What the browser's keys do, under its list.
fn browse_hints(s: &State, t: &Theme) -> El {
    let machine = s.menu.browsing.as_ref().map(|m| s.data().label_of(m)).unwrap_or_default();
    let line = |key: &str, says: String| text(says).key(key).wrap().w_full().font(t.font.caption).color(t.p.muted);
    col()
        .key("browse-hints")
        .w_full()
        .px(t.space.md)
        .py(t.space.xs + t.space.xxs)
        .gap(t.space.xxs)
        .child(line("browse-hint-keys", "↵ Enter folder, then ↵ again to start".to_owned()))
        .child(line("browse-hint-edit", "Tab complete · ⌫ up · Esc back to + New".to_owned()))
        .child(line("browse-hint-home", format!("~ expands against {machine} $HOME")))
}

/// The query field over the items, ruled off from them.
fn search(s: &State, placeholder: &str, t: &Theme) -> El {
    let input = field(&s.menu.query, t.font.control, "menu-query", placeholder, placeholder, t)
        .w_full()
        .on_edit(|s: &mut State| &mut s.menu.query)
        .on_input_change(|s: &mut State, _tx: &mut Tx| s.menu_query_changed())
        .on_focus_change(|s: &mut State, focused: bool, _tx: &mut Tx| s.focus_moved(KeyFocus::Other, focused));
    let inset = t.space.xs + t.space.xxs;
    col().w_full().child(col().w_full().px(inset).pb(inset).child(input)).child(hairline(t))
}

fn item_row(menu: Menu, at: usize, item: &MenuItem, highlighted: bool, t: &Theme) -> El {
    let plain = matches!(item.pick, Pick::Folder(_) | Pick::OtherFolder | Pick::Browse(_) | Pick::Enter(_) | Pick::Note);
    let role = if plain { "menuitem" } else { "menuitemcheckbox" };
    let pick = item.pick.clone();
    let line = row().key(item_key(at)).label(item.label.clone()).w_full().px(t.space.md).py(t.space.xs + t.space.xxs).gap(t.space.sm);
    let line = if menu == Menu::Mode { line } else { line.center_y() };
    let lead = if matches!(item.pick, Pick::Enter(_)) { glyph(&FOLDER, size::META_ICON).color(t.p.muted) } else { check(item.checked, t) };
    // An offline machine's row stays readable in muted ink and takes no press.
    let mut line = if item.enabled {
        button(line).hover_fill(t.p.hover).on_press(move |s: &mut State, tx: &mut Tx| s.pick(menu, pick.clone(), tx))
    } else {
        line.disabled(true)
    }
    .role(role)
    .checked(item.checked)
    .child(lead);
    let ink = if item.enabled { t.p.text } else { t.p.muted };
    // A row whose label is its whole folder gets the folder as a tooltip only while the label is cut.
    let echo = item.help.as_deref() == Some(item.label.as_str());
    if let Some(help) = item.help.as_ref().filter(|_| !echo) {
        line = line.help(help.clone());
    }
    if let Some(stored) = &item.tag_color {
        line = line.child(el().key("swatch").size(size::SWATCH, size::SWATCH).radius(radii::PILL).fill(t.p.tag(stored, &item.label)));
    }
    let label = text(item.label.clone()).key("label").dir(Direction::Auto).shrink().truncate().font(t.font.detail).color(ink);
    let label = if echo { label.help_when_truncated(item.label.clone()) } else { label };
    if menu == Menu::Mode {
        let detail = item.detail.clone().unwrap_or_default();
        let detail = text(detail).key("detail").wrap().w_full().font(t.font.caption).color(t.p.muted_on(highlighted));
        line = line.child(col().grow(size::FILL).min_w(size::ZERO).child(label).child(detail));
    } else {
        line = line.child(label);
    }
    if let Some(detail) = item.detail.as_ref().filter(|_| menu != Menu::Mode) {
        // The browser's Start row names its machine in the accent, with the Return that takes it.
        let starts = menu == Menu::Browse && matches!(item.pick, Pick::Folder(_)) && highlighted;
        let (says, ink) = if starts { (format!("{detail} ↵"), t.p.accent) } else { (detail.clone(), t.p.muted_on(highlighted)) };
        let says = text(says).key("detail").shrink_by(DETAIL_GIVES_WAY).min_w(t.min_text_w()).truncate().font(t.font.caption).color(ink);
        line = line.child(el().grow(size::FILL)).child(says);
    }
    if highlighted { line.fill(t.p.highlight) } else { line }
}

/// A picked item's check, or an empty slot as wide.
fn check(on: bool, t: &Theme) -> El {
    if on { glyph(&CHECK, size::META_ICON).color(t.p.accent) } else { el().size(size::META_ICON, size::META_ICON) }
}
