//! The `/` menu over the box and the argument hint after the caret. The menu hangs a gap above the box from its left
//! edge, as wide as the box up to 32 em, and never takes focus: the box keeps the caret and its keys
//! (`chat::slash::menu`), a press on a row runs it, the pointer moves the highlight. Each row is the command in mono
//! and the accent, the alias that matched, its description and where it comes from.

use crate::WindowShell;
use rune::{Align, Cx, El, Side, col, el, row, text};

use super::COMPOSER_BOX;
use crate::chat::slash::{Row, no_list_line, no_match_line, not_own_line, row_hint};
use crate::state::State;
use crate::state::chat::reveal::{SLASH_MENU, slash_row};
use crate::tokens::chat::{DOCK_MENU_MAX_H, GHOST_GAP};
use crate::tokens::transcript::TOP_RULE;
use crate::tokens::{Theme, bars, radii, size};
use crate::views::parts::hard_scrolling;

/// The menu's width: the box's, up to the menus' widest.
pub(super) fn menu_w(s: &State, t: &Theme) -> f32 {
    let [_, _, w, _] = s.chat.pane();
    if w > size::ZERO { t.dock_content_w(w).min(t.dock_menu_w()) } else { t.dock_menu_w() }
}

/// The room for a menu over `anchor`: from the pane's top (below the header) to the menu's foot, once laid out.
pub(super) fn room(s: &State, cx: &Cx<WindowShell>, anchor: &str) -> Option<f32> {
    let [_, top, _, _] = cx.layout(anchor)?;
    let [_, pane_top, _, pane_h] = s.chat.pane();
    (pane_h > size::ZERO).then_some(top - size::MENU_GAP - pane_top)
}

/// A dock menu's width when hung from `anchor`'s left edge (`Align::Start`): `menu_w`, never past the box's right
/// edge, which it runs to rather than leave a strip of the text under it showing; from its right edge (`Align::End`),
/// never past the box's left.
pub(super) fn surface_w(anchor: &str, align: Align, s: &State, cx: &Cx<WindowShell>, t: &Theme) -> f32 {
    match (cx.layout(COMPOSER_BOX), cx.layout(anchor), align) {
        (Some([bx, _, _, _]), Some([ax, _, aw, _]), Align::End) => menu_w(s, t).min(ax + aw - bx),
        (Some([bx, _, bw, _]), Some([ax, ..]), _) => {
            let (w, whole) = (menu_w(s, t), bx + bw - ax);
            if whole - w < t.dock_menu_strip() { whole } else { w }
        }
        _ => menu_w(s, t),
    }
}

/// A dock menu's surface (`rounded-lg border bg-surface shadow-lg`), `surface_w` wide, over `anchor`'s left edge.
pub(super) fn surface(key: &str, anchor: &str, s: &State, cx: &Cx<WindowShell>, t: &Theme) -> El {
    surface_at(key, anchor, Align::Start, s, cx, t)
}

/// `surface` lined up with `anchor`'s edge `align` names.
pub(super) fn surface_at(key: &str, anchor: &str, align: Align, s: &State, cx: &Cx<WindowShell>, t: &Theme) -> El {
    col()
        .key(key)
        .w(surface_w(anchor, align, s, cx, t))
        .radius(radii::CARD)
        .clip_rounded(radii::CARD)
        .fill(t.p.raised)
        .border(size::BORDER, t.p.border)
        .shadow(size::SHADOW_Y, size::SHADOW_BLUR, t.p.shadow)
        .preserve_focus_on_press(true)
        .anchored_fit(anchor, Side::Top, align, size::MENU_GAP)
}

/// A dim line under or in place of the rows (`px-3 py-1.5 text-[11px]`).
pub(super) fn foot(key: &str, says: String, t: &Theme) -> El {
    text(says).key(key).w_full().px(t.space.md).py(t.queue_pad_y()).wrap_anywhere().font(t.font.detail).color(t.p.muted)
}

/// The open `/` menu, when the caret is in a command word.
pub(super) fn menu(s: &State, cx: &Cx<WindowShell>, t: &Theme) -> Option<El> {
    let query = s.slash_query()?.to_owned();
    s.chat()?;
    let provider = s.chat_provider()?;
    let list = s.chat_commands();
    let max_h = room(s, cx, COMPOSER_BOX).map_or(DOCK_MENU_MAX_H, |room| t.dock_menu_h(room));
    let menu = surface(SLASH_MENU, COMPOSER_BOX, s, cx, t).max_h(max_h).role("listbox").label("Commands");
    let Some(list) = list else { return Some(menu.child(foot("slash-empty", no_list_line(provider), t))) };
    let (ranked, active) = s.slash_ranked();
    let body = if ranked.is_empty() {
        foot("slash-empty", no_match_line(&query), t)
    } else {
        let rows = ranked.iter().map(|(r, alias)| command(r, alias.as_deref(), active.as_deref() == Some(r.name.as_str()), t));
        hard_scrolling(col().key("slash-rows").w_full().children(rows), t).w_full().shrink().min_h(size::ZERO)
    };
    let own = (!list.own).then(|| foot("slash-not-own", not_own_line(provider), t).border_sides(TOP_RULE, t.p.border));
    Some(menu.child(body).children(own))
}

fn command(r: &Row, alias: Option<&str>, active: bool, t: &Theme) -> El {
    let p = t.p;
    let (run, hover) = (r.name.clone(), r.name.clone());
    let dim = |key: &str, says: String| text(says).key(key).font(t.font.detail).color(p.muted_on(active));
    let name = text(format!("/{}", r.name)).key("name").max_w(t.command_name_max_w()).truncate().font(t.font.t.mono_chip).color(p.accent);
    let line = row()
        .key(slash_row(&r.name))
        .role("option")
        .description(row_hint(&r.name))
        .checked(active)
        .w_full()
        .px(t.space.md)
        .py(t.queue_pad_y())
        .gap(t.space.sm)
        .center_y()
        .on_hover(move |s: &mut WindowShell| s.session_mut().slash_hover(&hover))
        .on_press(move |s: &mut WindowShell| s.session_mut().pick_slash(&run, ccm_domain::backend::chat::SendMode::Steer))
        .child(name)
        .children(alias.map(|a| dim("alias", format!("({a})"))))
        .child(dim("about", r.description.clone()).help_when_truncated(r.description.clone()).grow(size::FILL).min_w(size::ZERO).truncate())
        .children(r.source.map(|src| dim("source", src.tag().to_owned())));
    if active { line.fill(p.highlight) } else { line }
}

/// The argument hint after `/name ` (`text-sm text-dim`, a gap after the caret, cut where the text ends, at the scroll
/// bar's gutter); the caret is read only while there is one to draw.
pub(super) fn ghost(s: &State, cx: &Cx<WindowShell>, t: &Theme) -> Vec<El> {
    let Some(hint) = s.slash_ghost() else { return Vec::new() };
    let Some([x, y, w, h]) = cx.caret(super::COMPOSER) else { return Vec::new() };
    let left = x + w + GHOST_GAP;
    let room = t.dock_box_right(s.chat.pane()) - t.space.md - bars::CLASSIC_W - left;
    if room <= size::ZERO {
        return Vec::new();
    }
    let says = text(hint).key("slash-ghost").truncate().font(t.font.t.prose).color(t.p.muted);
    vec![el().key("slash-ghost-at").absolute(left, y).size(room, h).unmirrored().a11y_hidden().child(says)]
}
