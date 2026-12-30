//! A session's actions menu: anchored under the ⋯ that opened it, or at a right-click's point (a zero-size element
//! mounted there first). It flips and clamps inside the window, and a press, a wheel or Escape outside closes it.

use crate::WindowShell;
use rune::{Align, El, Side, Tx, col, el, text};

use super::super::parts::{button, menu_surface};
use crate::state::State;
use crate::state::row_menu::{MenuAnchor, POINT_KEY, RowAction, RowMenu, on_row_menu_key};
use crate::tokens::{Theme, ems, opacity, size};

pub(in crate::views) fn row_menu(s: &State, menu: &RowMenu, t: &Theme) -> Vec<El> {
    let actions = s.row_actions(&menu.session);
    let items = actions.into_iter().enumerate().map(|(at, action)| item(menu, action, at == s.menu.cursor, t));
    let surface = col()
        .key("row-menu")
        .role("menu")
        .label("Session actions")
        .anchored_fit(menu.anchor_key(), Side::Bottom, Align::Start, size::MENU_GAP)
        .min_w(t.em(ems::MENU_MIN));
    let surface = menu_surface(surface, t)
        .modal_wheel_outside(true)
        .on_key_preview(|w: &mut WindowShell, ev, tx| on_row_menu_key(w.session_mut(), ev, tx))
        .children(items);
    let point = match menu.anchor {
        MenuAnchor::Point(at) => Some(el().key(POINT_KEY).absolute(at.x, at.y).size(size::ZERO, size::ZERO).unmirrored().a11y_hidden()),
        MenuAnchor::More => None,
    };
    point.into_iter().chain([surface]).collect()
}

fn item(menu: &RowMenu, action: RowAction, highlighted: bool, t: &Theme) -> El {
    let (label, session) = (action.label(), menu.session.clone());
    let color = if matches!(action, RowAction::Delete(_)) { t.p.danger } else { t.p.text };
    let line = button(rune::row().key(action.key()).label(label.clone()).w_full().px(t.space.md).py(t.space.xs + t.space.xxs).center_y())
        .role("menuitem")
        .child(text(label).font(t.font.detail).color(color));
    let line = if action.enabled() {
        line.hover_fill(t.p.hover)
            .on_press(move |s: &mut WindowShell, tx: &mut Tx| s.session_mut().take_row_action(session.clone(), action.clone(), tx))
    } else {
        line.opacity(opacity::DISABLED_SOFT).disabled(true)
    };
    if highlighted { line.fill(t.p.highlight) } else { line }
}
