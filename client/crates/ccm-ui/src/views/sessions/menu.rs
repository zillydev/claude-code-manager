//! A drawn menu under its trigger: a search field for the menus that filter as you type, the items (a check on picked
//! ones, a swatch on a tag, the highlighted one filled; the mode menu stacks each description under its name), and the
//! tag menu's archived toggle. The surface is a focusable modal: a press outside closes it and its own key preview
//! works ↑/↓/Return; presses inside keep the field focused.

use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{Direction, El, Side, Tx, col, el, row, text};

use super::super::parts::{button, field, glyph, hairline, menu_surface, scrolling};
use crate::state::menus::{item_key, on_menu_key};
use crate::state::{Menu, MenuItem, Pick, State};
use crate::tokens::glyphs::CHECK;
use crate::tokens::{Theme, ems, radii, size};

pub(in crate::views) fn menu(s: &State, menu: Menu, t: &Theme) -> El {
    let items = s.menu_items(menu);
    let rows = items.iter().enumerate().map(|(at, item)| item_row(menu, at, item, at == s.menu.cursor, t));
    let list = scrolling(col().key("menu-items").w_full().shrink().min_h(size::ZERO).children(rows), t);
    let surface =
        col().key("menu").role("menu").label(menu.label()).anchored_fit(menu.anchor(), Side::Bottom, menu.align(), size::MENU_GAP);
    // The mode menu is a fixed `w-64`, its descriptions wrapping under the names.
    let surface =
        if menu == Menu::Mode { surface.w(t.em(ems::MODE_MENU)) } else { surface.min_w(t.em(ems::MENU_MIN)).max_w(size::MENU_MAX_W) };
    let mut surface = menu_surface(surface, t).on_key_preview(on_menu_key);
    if let Some(placeholder) = menu.search() {
        surface = surface.child(search(s, placeholder, t));
    }
    if items.is_empty() {
        let empty = text("Nothing matches").key("menu-empty").font(t.font.detail).color(t.p.muted);
        surface = surface.child(row().w_full().px(t.space.md).py(t.space.xs + t.space.xxs).child(empty));
    }
    surface = surface.child(list);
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
    let role =
        if matches!(item.pick, Pick::Folder(_) | Pick::OtherFolder | Pick::NewProvider(_)) { "menuitem" } else { "menuitemcheckbox" };
    let pick = item.pick.clone();
    let line = row().key(item_key(at)).label(item.label.clone()).w_full().px(t.space.md).py(t.space.xs + t.space.xxs).gap(t.space.sm);
    let mut line = button(if menu == Menu::Mode { line } else { line.center_y() })
        .role(role)
        .checked(item.checked)
        .hover_fill(t.p.hover)
        .on_press_tx(move |s: &mut State, tx: &mut Tx| s.pick(menu, pick.clone(), tx))
        .child(check(item.checked, t));
    if let Some(stored) = &item.tag_color {
        line = line.child(el().key("swatch").size(size::SWATCH, size::SWATCH).radius(radii::PILL).fill(t.p.tag(stored, &item.label)));
    }
    let label = text(item.label.clone()).key("label").dir(Direction::Auto).shrink().truncate().font(t.font.detail).color(t.p.text);
    if menu == Menu::Mode {
        let detail = item.detail.clone().unwrap_or_default();
        let detail = text(detail).key("detail").wrap().w_full().font(t.font.caption).color(t.p.muted);
        line = line.child(col().grow(size::FILL).min_w(size::ZERO).child(label).child(detail));
    } else {
        line = line.child(label);
    }
    if let Some(detail) = item.detail.as_ref().filter(|_| menu != Menu::Mode) {
        line = line
            .child(el().grow(size::FILL))
            .child(text(detail.clone()).key("detail").shrink().truncate().font(t.font.caption).color(t.p.muted));
    }
    if highlighted { line.fill(t.p.hover) } else { line }
}

/// A picked item's check, or an empty slot as wide.
fn check(on: bool, t: &Theme) -> El {
    if on { glyph(&CHECK, size::META_ICON).color(t.p.accent) } else { el().size(size::META_ICON, size::META_ICON) }
}
