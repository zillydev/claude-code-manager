//! The model menu over its chip (`ModelMenu.tsx`, ⌥P or the chip), so it opens over the toolbar however tall the box:
//! a numbered row per model (its name, what it is for, the session's ticked), the highlighted one offering "This
//! session only" (Tab), "More models" past the first five; the strip of the highlighted model's efforts (Claude) or
//! the session's modes (Agy), Claude's ultracode toggle (U) where offered, the note while a turn runs and the keys
//! line. Like the `/` menu it never takes focus: the box routes its keys (`chat::model::menu`).

use ccm_domain::Provider;
use rune::{Cx, El, col, el, row, text};

use super::MODEL_CHIP;
use super::slash::{foot, room, surface};
use crate::chat::model::{
    self, ITS_DEFAULT, MAX, MAX_NOTE, Menu, MenuAction, ModelRow, SESSION_BUTTON, SESSION_TOOLTIP, Scope, Shown, ULTRACODE,
    ULTRACODE_ABOUT, keys_line, level_label, modes, more_label, no_models_line, running_line, strip, strip_line, visible_count,
};
use crate::state::State;
use crate::state::chat::reveal::{self, MODEL_MENU, MODEL_MORE};
use crate::tokens::chat::{CARD_ICON, DOCK_MENU_ROW_H, KEY_HINT_OPACITY, RING_W};
use crate::tokens::glyphs::CHECK;
use crate::tokens::transcript::TOP_RULE;
use crate::tokens::{Theme, opacity, radii, size};
use crate::views::parts::{glyph, hard_scrolling};

/// The open model menu.
pub(super) fn menu(s: &State, cx: &Cx<State>, t: &Theme) -> Option<El> {
    let menu = s.chat.model.clone()?;
    let provider = s.chat_provider()?;
    let (rows, shown) = s.model_rows();
    let surface = surface(MODEL_MENU, MODEL_CHIP, s, cx, t).role("menu").label("Model");
    let surface = match room(s, cx, MODEL_CHIP) {
        Some(room) => surface.max_h(t.model_menu_h(room)),
        None => surface,
    };
    if rows.is_empty() {
        return Some(surface.child(foot("model-empty", no_models_line(provider), t)));
    }
    let visible = visible_count(&rows, menu.more);
    let mut list: Vec<El> = rows.iter().take(visible).enumerate().map(|(i, r)| model_row(&menu, i, r, t)).collect();
    if visible < rows.len() {
        list.push(more(menu.active == Some(visible), visible, rows.len() - visible, t));
    }
    let modes = modes(provider, s.chat().and_then(|c| c.info.as_ref()));
    let strip = strip_part(&menu, &rows[..visible], &shown, provider, &modes, t);
    let running =
        s.chat().is_some_and(|c| c.busy()).then(|| foot("model-running", running_line(provider), t).border_sides(TOP_RULE, t.p.border));
    let keys = keys_part(provider, &menu, &shown, t);
    let rows = hard_scrolling(col().key("model-rows").w_full().children(list), t).w_full().shrink().min_h(size::ZERO);
    Some(surface.child(rows).child(strip).children(running).child(keys))
}

/// The keys line: the longer default-scope line always lays out, so Tab to the session button never changes the menu's
/// height (`ModelMenu.tsx` stacks both in one grid cell); the session line draws over it while the button has focus.
fn keys_part(provider: Provider, menu: &Menu, shown: &Shown, t: &Theme) -> El {
    let line = |says: String| text(says).w_full().wrap_anywhere().font(t.font.t.meta).color(t.p.muted);
    let toggle = ultracode_offered(provider, menu, shown).is_some();
    let full = line(keys_line(provider, false, toggle)).key("keys-default");
    let cell = el().key("model-keys-cell").w_full();
    let cell = if menu.session_button {
        cell.child(full.opacity(opacity::HIDDEN).a11y_hidden()).child(line(keys_line(provider, true, toggle)).key("keys-session").pin(
            Some(size::ZERO),
            Some(size::ZERO),
            Some(size::ZERO),
            None,
        ))
    } else {
        cell.child(full)
    };
    col().key("model-keys").w_full().px(t.space.md).py(t.queue_pad_y()).border_sides(TOP_RULE, t.p.border).child(cell)
}

fn model_row(menu: &Menu, i: usize, r: &ModelRow, t: &Theme) -> El {
    let p = t.p;
    let active = menu.active == Some(i);
    let digit = text(if i < 9 { (i + 1).to_string() } else { String::new() }).font(t.font.t.mono_chip).color(p.muted);
    let about = text(r.description.clone().unwrap_or_default()).key("about").grow(size::FILL).min_w(size::ZERO).truncate();
    let session = active.then(|| {
        let b = row()
            .key("model-session")
            .role("button")
            .label(SESSION_BUTTON)
            .help(SESSION_TOOLTIP)
            .h(size::MORE)
            .px(t.space.sm)
            .gap(t.space.xs)
            .center_y()
            .radius(radii::CONTROL)
            .border(size::BORDER, p.border)
            .hover_border(p.accent)
            .preserve_focus_on_press(true)
            .on_press(move |s: &mut State| s.model_action(MenuAction::Pick { row: i, scope: Scope::Session }))
            .child(text(SESSION_BUTTON).font(t.font.t.meta).color(if menu.session_button { p.text } else { p.muted }))
            .child(text("Tab").font(t.font.t.meta).color(p.muted).opacity(KEY_HINT_OPACITY));
        if menu.session_button { b.border(RING_W, p.accent) } else { b }
    });
    let tick = row().key("tick").w(t.space.md).children((menu.opened == Some(i)).then(|| glyph(&CHECK, CARD_ICON).color(p.accent)));
    let line = row()
        .key(reveal::model_row(i))
        .role("menuitem")
        .checked(menu.opened == Some(i))
        .w_full()
        .h(DOCK_MENU_ROW_H)
        .px(t.space.md)
        .gap(t.space.sm)
        .center_y()
        .on_hover(move |s: &mut State| s.model_action(MenuAction::Highlight(i)))
        .on_press(move |s: &mut State| s.model_action(MenuAction::Pick { row: i, scope: Scope::Default }))
        .child(row().key("digit").w(t.space.md).justify_end().child(digit))
        .child(text(r.label.clone()).key("label").font(t.font.detail).color(p.text))
        .child(about.font(t.font.detail).color(p.muted))
        .children(session)
        .child(tick);
    if active { line.fill(p.hover) } else { line }
}

fn more(active: bool, at: usize, hidden: usize, t: &Theme) -> El {
    let line = row()
        .key(MODEL_MORE)
        .role("menuitem")
        .w_full()
        .h(DOCK_MENU_ROW_H)
        .pl(t.model_more_pad())
        .pr(t.space.md)
        .center_y()
        .on_hover(move |s: &mut State| s.model_action(MenuAction::Highlight(at)))
        .on_press(|s: &mut State| s.model_action(MenuAction::More))
        .child(text(more_label(hidden)).font(t.font.detail).color(t.p.muted));
    if active { line.fill(t.p.hover) } else { line }
}

/// The strip under the rows: the highlighted row's levels (the one a pick takes in the text colour, each pressable),
/// or why there are none; under it the note on max, kept as room while any shown row is on max.
fn strip_part(menu: &Menu, rows: &[ModelRow], shown: &Shown, provider: Provider, modes: &[String], t: &Theme) -> El {
    let p = t.p;
    let row_ = menu.active.and_then(|a| rows.get(a));
    let levels = row_.map(|r| model::levels(provider, r, modes).to_vec()).unwrap_or_default();
    let on = menu.level_on(strip(provider), &levels, shown);
    let line = row().key("model-strip").w_full().h(DOCK_MENU_ROW_H).px(t.space.md).gap(t.space.md).center_y();
    let line = match strip_line(provider, row_, &levels) {
        Some(says) => line.child(text(says).key("strip-says").shrink().truncate().font(t.font.detail).color(p.muted)),
        None => {
            let noun = if strip(provider) == model::Strip::Effort { "Effort" } else { "Mode" };
            let chips = levels.iter().map(|l| {
                let pick = l.clone();
                let ink = if on.as_deref() == Some(l.as_str()) { p.text } else { p.muted };
                text(level_label(strip(provider), l))
                    .key(format!("level-{l}"))
                    .role("button")
                    .preserve_focus_on_press(true)
                    .on_press(move |s: &mut State| s.model_level(pick.clone()))
                    .font(t.font.detail)
                    .color(ink)
            });
            let default = on.is_none().then(|| text(ITS_DEFAULT).key("its-default").shrink().truncate().font(t.font.detail).color(p.muted));
            line.child(text(noun).font(t.font.detail).color(p.muted)).children(chips).children(default)
        }
    };
    let max_anywhere = strip(provider) == model::Strip::Effort && menu.max_shown(rows, shown);
    let note = max_anywhere.then(|| {
        let note = text(MAX_NOTE).key("model-max").w_full().px(t.space.md).pb(t.queue_pad_y()).wrap_anywhere();
        let note = note.font(t.font.detail).color(p.muted);
        if on.as_deref() == Some(MAX) { note } else { note.opacity(opacity::HIDDEN) }
    });
    let toggle = ultracode_offered(provider, menu, shown).map(|on| ultracode_row(on, t));
    col().key("model-effort").w_full().border_sides(TOP_RULE, p.border).child(line).children(toggle).children(note)
}

/// Whether the ultracode toggle shows, and how it is set: Claude's, where its CLI offers it.
fn ultracode_offered(provider: Provider, menu: &Menu, shown: &Shown) -> Option<bool> {
    menu.ultracode_on(shown).filter(|_| strip(provider) == model::Strip::Effort)
}

/// The ultracode toggle under the effort strip: a box ticked while on, what it does, and its key.
fn ultracode_row(on: bool, t: &Theme) -> El {
    let p = t.p;
    let mark = el().key(if on { "ultracode-on" } else { "ultracode-off" }).size(size::CHECKBOX, size::CHECKBOX);
    let mark = mark.center().radius(radii::CHECKBOX);
    let mark = if on {
        mark.fill(p.accent_emphasis).child(glyph(&CHECK, size::CHECKBOX_ICON).color(p.on_accent))
    } else {
        mark.border(size::BORDER, p.border).fill(p.inset)
    };
    row()
        .key("model-ultracode")
        .role("checkbox")
        .checked(on)
        .label(ULTRACODE)
        .w_full()
        .h(DOCK_MENU_ROW_H)
        .px(t.space.md)
        .gap(t.space.sm)
        .center_y()
        .hover_fill(p.hover)
        .preserve_focus_on_press(true)
        .on_press(|s: &mut State| s.model_action(MenuAction::Ultracode))
        .child(mark)
        .child(text(ULTRACODE).font(t.font.detail).color(if on { p.text } else { p.muted }))
        .child(text(ULTRACODE_ABOUT).key("about").grow(size::FILL).min_w(size::ZERO).truncate().font(t.font.detail).color(p.muted))
        .child(text("U").font(t.font.t.meta).color(p.muted).opacity(KEY_HINT_OPACITY))
}
