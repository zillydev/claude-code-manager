//! The window's small menus, each a search field over its choices, or for the time filter's range the calendar.

use crate::WindowShell;
use rune::{Align, El, Side, Tx, col, el, row, text};

use super::super::find::month;
use super::super::parts::{button, drawn_menu, field, hairline, hard_scrolling};
use super::super::sessions::{check, key_hints};
use crate::state::TodosState;
use crate::state::menus::item_key;
use crate::state::todos::{Choice, Menu, MenuKind};
use crate::tokens::{Theme, ems, radii, size};

pub(super) fn menu(s: &TodosState, menu: &Menu, t: &Theme) -> El {
    let align = if matches!(menu.kind, MenuKind::TagFilter | MenuKind::When | MenuKind::Parent | MenuKind::Actions) {
        Align::End
    } else {
        Align::Start
    };
    let surface =
        col().key("todos-menu").role("menu").label(menu.kind.label()).anchored_fit(menu.kind.anchor(), Side::Bottom, align, size::MENU_GAP);
    let surface = drawn_menu(surface, |w| w.todos_mut().close_menus(), t).on_key_preview(WindowShell::preview);
    if let Some(shown) = menu.month {
        let says = if menu.from.is_some() { "Now the last day" } else { "Pick the first day" };
        let says = text(says).key("range-says").font(t.font.caption).color(t.p.muted);
        let picked: Vec<_> = menu.from.into_iter().collect();
        let grid = month(shown, s.today(), &picked, |w, by| w.todos_mut().step_month(by), |w, day| w.todos_mut().pick_day(day), t);
        return surface.child(col().key("todos-calendar").px(t.space.sm).py(t.space.xs).gap(t.space.xs).child(grid).child(says));
    }
    let choices = s.choices();
    let rows: Vec<El> = if choices.is_empty() {
        let says = match menu.kind {
            MenuKind::Claim => "No active workspace here can take it",
            MenuKind::Parent => "No todo here can take it",
            _ => "Nothing matches",
        };
        vec![text(says).key("menu-empty").px(t.space.md).py(t.space.xs + t.space.xxs).font(t.font.detail).color(t.p.muted)]
    } else {
        choices.iter().enumerate().map(|(at, c)| line(menu, at, c, t)).collect()
    };
    let list = hard_scrolling(col().key("menu-items").w_full().shrink().min_h(size::ZERO).children(rows), t);
    let wide = menu.kind.search().is_some();
    let surface = if wide { surface.w(size::MENU_MAX_W) } else { surface.min_w(t.em(ems::MODE_MENU)) };
    let surface = surface.children(menu.kind.search().map(|says| query(menu, says, t))).child(list.max_h(t.em(ems::MENU_LIST)));
    let legend: Option<&[(&str, &str)]> = match menu.kind {
        MenuKind::Tags | MenuKind::NewTags | MenuKind::TagFilter => Some(&[("↵", "tick"), ("↑↓", "move"), ("esc", "close")]),
        MenuKind::Blocker => Some(&[("↵", "wait for it"), ("↑↓", "move"), ("esc", "close")]),
        MenuKind::Parent => Some(&[("↵", "move under it"), ("↑↓", "move"), ("esc", "close")]),
        _ => None,
    };
    let foot = legend.map(|keys| {
        col().w_full().child(hairline(t)).child(
            row().w_full().px(t.space.md).pt(t.space.xs + t.space.xxs).pb(t.space.xxs).child(key_hints("todos-menu-legend", keys, t)),
        )
    });
    surface.children(foot)
}

fn query(menu: &Menu, says: &str, t: &Theme) -> El {
    let input = field(&menu.query, t.font.control, "todos-menu-query", says, says, t)
        .w_full()
        .on_edit(|w: &mut WindowShell| w.todos_mut().menu_query())
        .on_input_change(|w: &mut WindowShell, _tx: &mut Tx| w.todos_mut().menu_typed());
    let inset = t.space.xs + t.space.xxs;
    col().w_full().child(col().w_full().px(inset).pb(inset).child(input)).child(hairline(t))
}

fn line(menu: &Menu, at: usize, c: &Choice, t: &Theme) -> El {
    let lit = at == menu.cursor;
    let pick = c.pick.clone();
    let ticks = !matches!(menu.kind, MenuKind::Blocker | MenuKind::Claim | MenuKind::Parent | MenuKind::Actions);
    let swatch = c.tag.then(|| el().key("swatch").size(size::SWATCH, size::SWATCH).radius(radii::PILL).fill(t.p.tag("", &c.label)));
    let detail = c.detail.as_ref().map(|d| text(d.clone()).key("detail").font(t.font.caption).color(t.p.muted_on(lit)));
    let line = button(row().key(item_key(at)).label(c.label.clone()).w_full().px(t.space.md).py(t.space.xs + t.space.xxs).gap(t.space.sm))
        .center_y()
        .role(if ticks { "menuitemcheckbox" } else { "menuitem" })
        .checked(c.checked)
        .hover_fill(t.p.hover)
        .on_press(move |w: &mut WindowShell, tx: &mut Tx| w.todos_mut().take_choice(&pick, tx))
        .children(ticks.then(|| check(c.checked, t)))
        .children(swatch)
        .child(text(c.label.clone()).key("label").grow(size::FILL).min_w(size::ZERO).truncate().font(t.font.detail).color(t.p.text))
        .children(detail);
    if lit { line.fill(t.p.highlight) } else { line }
}
