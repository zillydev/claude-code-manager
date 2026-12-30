//! A turn's actions menu: at a right-click's point (a zero-size element mounted there first) or under the head's ⋯. It
//! flips and clamps inside the window; a press, a wheel or Escape outside closes it. A turn with no actions says so.

use crate::WindowShell;
use rune::{Align, El, Side, col, el, row, text};

use crate::state::State;
use crate::state::row_menu::{MenuAnchor, POINT_KEY};
use crate::state::turn_menu::{TurnAction, TurnMenu, on_turn_menu_key};
use crate::tokens::transcript::DROPDOWN_MIN_W;
use crate::tokens::{Theme, ems, opacity, size};
use crate::views::parts::{button, menu_surface};

pub fn turn_menu(s: &State, menu: &TurnMenu, t: &Theme) -> Vec<El> {
    let actions = s.turn_actions(&menu.row);
    let surface = col().key("turn-menu").role("menu").label("Message actions").anchored_fit(
        menu.anchor_key(),
        Side::Bottom,
        Align::Start,
        size::MENU_GAP,
    );
    let surface = match menu.anchor {
        MenuAnchor::Point(_) => surface.min_w(t.em(ems::MENU_MIN)),
        MenuAnchor::More => surface.min_w(DROPDOWN_MIN_W),
    };
    let mut surface = menu_surface(surface, t)
        .modal_wheel_outside(true)
        .on_key_preview(|w: &mut WindowShell, ev, tx| on_turn_menu_key(w.session_mut(), ev, tx));
    if actions.is_empty() {
        let none = text("No actions").key("turn-no-actions").font(t.font.detail).color(t.p.muted);
        surface = surface.child(row().w_full().px(t.space.md).py(t.space.xs + t.space.xxs).child(none));
    }
    let items = actions.into_iter().enumerate().map(|(at, action)| item(s, menu, action, at == s.menu.cursor, t));
    let point = match menu.anchor {
        MenuAnchor::Point(at) => Some(el().key(POINT_KEY).absolute(at.x, at.y).size(size::ZERO, size::ZERO).unmirrored().a11y_hidden()),
        MenuAnchor::More => None,
    };
    point.into_iter().chain([surface.children(items)]).collect()
}

fn item(s: &State, menu: &TurnMenu, action: TurnAction, highlighted: bool, t: &Theme) -> El {
    let label = action.label();
    let line = button(row().key(action.key()).label(label).help(action.help()).w_full().px(t.space.md).py(t.space.xs + t.space.xxs))
        .role("menuitem")
        .center_y()
        .child(text(label).font(t.font.detail).color(t.p.text));
    let line = if s.turn_action_enabled(&menu.row, action) {
        let menu = menu.clone();
        line.hover_fill(t.p.hover).on_press(move |s: &mut WindowShell| s.session_mut().take_turn_action(&menu, action))
    } else {
        line.opacity(opacity::DISABLED_SOFT).disabled(true)
    };
    if highlighted { line.fill(t.p.highlight) } else { line }
}
