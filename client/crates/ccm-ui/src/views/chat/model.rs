//! The model panel over its chip (⌥P or the chip), so it opens over the toolbar however tall the box: on a start screen
//! the three provider tabs (Tab and ⇧Tab switch), then a numbered row per model (its name, what it is for, the
//! session's ticked), "More models" past the first five; the session's model's efforts, Claude's ultracode where
//! offered, and the footer naming what new sessions start on with "Save as default". A narrow panel drops the part
//! names' column and the key hints. Every press applies at once. Like the `/` menu it never takes focus: the box routes
//! its keys (`chat::model::menu`). A press outside it closes it and goes on to what it lands on.

use ccm_domain::Provider;
use rune::{Cx, El, PointerButton, PointerEvent, Tx, col, el, row, text};

use super::MODEL_CHIP;
use super::slash::{foot, room, surface, surface_w};
use crate::chat::model::{
    EFFORT, FAST, FAST_ABOUT, Menu, MenuAction, ModelRow, NEW_SESSIONS, SAVE_DEFAULT, SAVE_DEFAULT_TOOLTIP, Shown, TAB_HINT, ULTRACODE,
    ULTRACODE_ABOUT, effort_glyph, fit, more_label, no_effort_line, no_models_line, shown_name, visible_count,
};
use crate::state::State;
use crate::state::chat::reveal::{self, MODEL_MENU, MODEL_MORE};
use crate::tokens::chat::{CARD_ICON, DOCK_MENU_ROW_H, KEY_HINT_OPACITY, LEVEL_IDLE_OPACITY};
use crate::tokens::glyphs::CHECK;
use crate::tokens::transcript::{BOTTOM_RULE, TOP_RULE};
use crate::tokens::{Theme, Tone, radii, size};
use crate::views::parts::{glyph, padded_scrolling, provider_glyph};

/// The open model panel.
pub(super) fn menu(s: &State, cx: &Cx<State>, t: &Theme) -> Option<El> {
    let menu = s.chat.model.clone()?;
    let provider = s.chat_provider()?;
    let (rows, shown) = s.model_rows();
    // Inset by the border, so a lit row's fill stays inside the outline.
    let surface = surface(MODEL_MENU, MODEL_CHIP, s, cx, t).role("menu").label("Model").padding(size::BORDER);
    let surface = surface.on_any_press(close_outside(cx.layout(MODEL_CHIP), State::close_model_menu));
    let surface = match room(s, cx, MODEL_CHIP) {
        Some(room) => surface.max_h(t.model_menu_h(room)),
        None => surface,
    };
    let surface = surface.children(s.start_tab().map(|tab| tabs(tab, t)));
    if rows.is_empty() {
        return Some(surface.child(foot("model-empty", no_models_line(provider), t)));
    }
    let ticked = s.model_ticked(&rows, &shown);
    let visible = visible_count(&rows, menu.more);
    let mut list: Vec<El> = rows.iter().take(visible).enumerate().map(|(i, r)| model_row(&menu, ticked, i, r, t)).collect();
    if visible < rows.len() {
        list.push(more(menu.active == Some(visible), rows.len() - visible, t));
    }
    let label = ticked.and_then(|at| rows.get(at)).map_or_else(|| shown_name(s.chat_models(), &shown), |r| r.label.clone());
    let efforts = ticked.and_then(|at| rows.get(at)).map(|r| r.efforts.as_slice()).unwrap_or_default();
    let fast_about = ticked.and_then(|at| rows.get(at)).and_then(|r| r.fast_description.as_deref()).unwrap_or(FAST_ABOUT);
    let rows = padded_scrolling(col().key("model-rows").w_full().children(list), t).w_full().shrink().min_h(size::ZERO);
    let compact = t.model_compact(surface_w(MODEL_CHIP, rune::Align::Start, s, cx, t), efforts.len());
    let toggle = match provider {
        Provider::Claude => shown.ultracode.map(|on| {
            toggle_row(
                ToggleRow {
                    key: "model-ultracode",
                    mark: "ultracode",
                    label: ULTRACODE,
                    about: ULTRACODE_ABOUT,
                    shortcut: "U",
                    action: MenuAction::Ultracode,
                    on,
                    compact,
                },
                t,
            )
        }),
        Provider::Codex => shown.fast.map(|on| {
            toggle_row(
                ToggleRow {
                    key: "model-fast",
                    mark: "fast",
                    label: FAST,
                    about: fast_about,
                    shortcut: "F",
                    action: MenuAction::Fast,
                    on,
                    compact,
                },
                t,
            )
        }),
        Provider::Agy => None,
    };
    let strip = strip(efforts, &label, &shown, compact, t);
    let settings = col().key("model-effort").w_full().border_sides(TOP_RULE, t.p.border).child(strip).children(toggle);
    let (default_provider, starts) = s.model_default();
    Some(surface.child(rows).child(settings).child(footer(default_provider, starts, t)))
}

/// Closes a dock panel with `close` on a button going down outside it, watched passively so the press still reaches
/// what it lands on (Stop, the draft's caret). Its chip is left to its own toggle, which would otherwise reopen what this
/// closed.
pub(super) fn close_outside(
    chip: Option<[f32; 4]>,
    close: fn(&mut State) -> bool,
) -> impl Fn(&mut State, PointerButton, PointerEvent, &mut Tx) {
    move |s, _, p, _| {
        let inside = (0.0..=p.w).contains(&p.x) && (0.0..=p.h).contains(&p.y);
        let on_chip = chip.is_some_and(|[x, y, w, h]| (x..=x + w).contains(&p.window_x) && (y..=y + h).contains(&p.window_y));
        if !inside && !on_chip {
            close(s);
        }
    }
}

/// A start screen's provider tabs, `on` marked, each pressable, and Tab's hint.
fn tabs(on: Provider, t: &Theme) -> El {
    let p = t.p;
    let tab = |provider: Provider| {
        let chosen = provider == on;
        let (mark, ink) = if chosen { (Tone::Accent, Tone::Text) } else { (Tone::Muted, Tone::Muted) };
        let chip = row()
            .key(format!("model-tab-{}", provider.as_str()))
            .role("tab")
            .checked(chosen)
            .label(provider.who())
            .px(t.space.sm)
            .py(t.space.xxs)
            .gap(t.space.xs)
            .center_y()
            .radius(radii::CONTROL)
            .hover_fill(p.hover)
            .preserve_focus_on_press(true)
            .on_press(move |s: &mut State| s.model_tab(provider))
            .child(provider_glyph(provider, t.font.detail.size, mark, t))
            .child(text(provider.who()).font(t.font.detail).color(p.tone(ink)));
        if chosen { chip.fill(p.hover).border(size::BORDER, p.border) } else { chip }
    };
    row()
        .key("model-tabs")
        .role("tablist")
        .w_full()
        .h(DOCK_MENU_ROW_H)
        .px(t.space.sm)
        .gap(t.space.xs)
        .center_y()
        .border_sides(BOTTOM_RULE, p.border)
        .children(Provider::ALL.map(tab))
        .child(el().grow(size::FILL))
        .child(hint(TAB_HINT, t))
}

fn model_row(menu: &Menu, ticked: Option<usize>, i: usize, r: &ModelRow, t: &Theme) -> El {
    let p = t.p;
    let active = menu.active == Some(i);
    let digit = text(if i < 9 { (i + 1).to_string() } else { String::new() }).font(t.font.t.mono_chip).color(p.muted_on(active));
    let about = text(r.description.clone().unwrap_or_default()).key("about").grow(size::FILL).min_w(size::ZERO).truncate();
    let tick = row().key("tick").w(t.space.md).children((ticked == Some(i)).then(|| glyph(&CHECK, CARD_ICON).color(p.accent)));
    let line = row()
        .key(reveal::model_row(i))
        .role("menuitem")
        .checked(ticked == Some(i))
        .w_full()
        .h(DOCK_MENU_ROW_H)
        .px(t.space.md)
        .gap(t.space.sm)
        .center_y()
        .on_press(move |s: &mut State| s.model_action(MenuAction::Pick(i)))
        .child(tick)
        .child(row().key("digit").w(t.space.md).justify_end().child(digit))
        .child(text(r.label.clone()).key("label").font(t.font.detail).color(p.text))
        .child(about.font(t.font.detail).color(p.muted_on(active)));
    if active { line.fill(p.highlight) } else { line.hover_fill(p.hover) }
}

fn more(active: bool, hidden: usize, t: &Theme) -> El {
    let line = row()
        .key(MODEL_MORE)
        .role("menuitem")
        .w_full()
        .h(DOCK_MENU_ROW_H)
        .pl(t.model_more_pad())
        .pr(t.space.md)
        .center_y()
        .on_press(|s: &mut State| s.model_action(MenuAction::More))
        .child(text(more_label(hidden)).font(t.font.detail).color(t.p.muted_on(active)));
    if active { line.fill(t.p.highlight) } else { line.hover_fill(t.p.hover) }
}

/// A key hint at a row's right.
fn hint(keys: &str, t: &Theme) -> El {
    text(keys.to_owned()).font(t.font.t.meta).color(t.p.muted).opacity(KEY_HINT_OPACITY)
}

/// A part's name in the column its controls line up after.
fn part(name: &str, t: &Theme) -> El {
    text(name.to_owned()).w(t.model_part_w()).font(t.font.detail).color(t.p.muted)
}

/// The session's model's efforts (the one it runs at a pill, its glyph in the accent; the rest dim, each pressable), or
/// why there are none; `compact`, the levels alone.
fn strip(efforts: &[String], label: &str, shown: &Shown, compact: bool, t: &Theme) -> El {
    let p = t.p;
    let line = row().key("model-strip").w_full().min_h(DOCK_MENU_ROW_H).px(t.space.md).gap(t.space.xs).center_y();
    if efforts.is_empty() {
        return line.child(text(no_effort_line(label)).key("strip-says").shrink().truncate().font(t.font.detail).color(p.muted));
    }
    let on = fit(efforts, shown.level());
    let levels = efforts.iter().map(|l| {
        let level = l.clone();
        let chosen = on.as_deref() == Some(l.as_str());
        let mark = effort_glyph(l).map(|g| {
            let g = text(g).font(t.font.detail);
            if chosen { g.color(p.accent) } else { g.color(p.muted).opacity(LEVEL_IDLE_OPACITY) }
        });
        let chip = row()
            .key(format!("level-{l}"))
            .role("button")
            .checked(chosen)
            .px(t.space.xs)
            .py(t.space.xxs)
            .gap(t.space.xs)
            .center_y()
            .radius(radii::CONTROL)
            .hover_fill(p.hover)
            .preserve_focus_on_press(true)
            .on_press(move |s: &mut State| s.model_action(MenuAction::Effort(level.clone())))
            .children(mark)
            .child(text(l.clone()).key("level").font(t.font.detail).color(if chosen { p.text } else { p.muted }));
        if chosen { chip.fill(p.highlight).border(size::BORDER, p.border) } else { chip }
    });
    if compact {
        return line.flex_wrap().py(t.space.xxs).children(levels);
    }
    line.child(part(EFFORT, t)).children(levels).child(el().grow(size::FILL)).child(hint("← →", t))
}

struct ToggleRow<'a> {
    key: &'static str,
    mark: &'static str,
    label: &'static str,
    about: &'a str,
    shortcut: &'static str,
    action: MenuAction,
    on: bool,
    compact: bool,
}

/// A provider toggle under the effort strip (Claude's Ultracode, Codex's Fast): a ticked box while on, description, and
/// its key hint; `compact` puts the box first and drops the key hint.
fn toggle_row(spec: ToggleRow<'_>, t: &Theme) -> El {
    let p = t.p;
    let mark_key = if spec.on { format!("{}-on", spec.mark) } else { format!("{}-off", spec.mark) };
    let mark = el().key(mark_key).size(size::CHECKBOX, size::CHECKBOX);
    let mark = mark.center().radius(radii::CHECKBOX);
    let mark = if spec.on {
        mark.fill(p.accent_emphasis).child(glyph(&CHECK, size::CHECKBOX_ICON).color(p.on_accent))
    } else {
        mark.border(size::BORDER, p.border).fill(p.inset)
    };
    let name = if spec.compact { text(spec.label).font(t.font.detail) } else { part(spec.label, t) };
    let name = name.color(if spec.on { p.text } else { p.muted });
    let about = text(spec.about.to_owned()).key("about").grow(size::FILL).min_w(size::ZERO).truncate().font(t.font.detail).color(p.muted);
    let action = spec.action;
    let line = row()
        .key(spec.key)
        .role("checkbox")
        .checked(spec.on)
        .label(spec.label)
        .w_full()
        .h(DOCK_MENU_ROW_H)
        .px(t.space.md)
        .gap(t.space.sm)
        .center_y()
        .hover_fill(p.hover)
        .preserve_focus_on_press(true)
        .on_press(move |s: &mut State| s.model_action(action.clone()));
    if spec.compact {
        line.child(mark).child(name).child(about)
    } else {
        line.child(name).child(mark).child(about).child(hint(spec.shortcut, t))
    }
}

/// What new sessions start on, and the button that makes this session's choice that.
fn footer(provider: Provider, starts: String, t: &Theme) -> El {
    let p = t.p;
    let save = row()
        .key("model-save")
        .role("button")
        .label(SAVE_DEFAULT)
        .help(SAVE_DEFAULT_TOOLTIP)
        .h(size::MORE)
        .px(t.space.sm)
        .gap(t.space.xs)
        .center_y()
        .radius(radii::CONTROL)
        .border(size::BORDER, p.border)
        .hover_border(p.accent)
        .preserve_focus_on_press(true)
        .on_press(|s: &mut State| s.model_action(MenuAction::SaveDefault))
        .child(text(SAVE_DEFAULT).font(t.font.t.meta).color(p.text))
        .child(hint("⌘↵", t));
    row()
        .key("model-default")
        .w_full()
        .h(DOCK_MENU_ROW_H)
        .px(t.space.md)
        .gap(t.space.xs)
        .center_y()
        .border_sides(TOP_RULE, p.border)
        .child(text(NEW_SESSIONS).font(t.font.t.meta).color(p.muted))
        .child(provider_glyph(provider, t.font.t.meta.size, Tone::Muted, t))
        .child(text(starts).key("default-text").grow(size::FILL).min_w(size::ZERO).truncate().font(t.font.t.meta).color(p.muted))
        .child(save)
}
