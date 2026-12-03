//! Settings' controls, styled as the Tauri app's Settings draws them: a labelled row, a segmented choice, a row of
//! tiles, checkboxes, the font size stepper, a picker that opens a drawn menu, and a text field saved on Return or
//! blur. Each press saves the whole document at once.

use ccm_domain::backend::settings::Config;
use rune::{Align, El, Tx, el, row, text};

use super::super::parts::{button, field as text_field, glyph};
use crate::state::settings::on_setting_key;
use crate::state::{Menu, State, TextSetting};
use crate::tokens::glyphs::{CHECK, MINUS, PLUS};
use crate::tokens::typography::base_size;
use crate::tokens::{Theme, Tone, ems, radii, size};

/// One of a choice's options: its stored value and its name.
pub(super) type Options = [(&'static str, &'static str)];

/// A setting's label on the left and its control on the right.
pub(super) fn labelled(label: &str, control: El, t: &Theme) -> El {
    row()
        .w_full()
        .gap(t.space.md)
        .center_y()
        .child(text(label.to_owned()).shrink().font(t.font.control).color(t.p.text))
        .child(el().grow(size::FILL))
        .child(control)
}

/// What a setting does, under it, in `tone`.
pub(super) fn hint(key: &str, says: &str, tone: Tone, t: &Theme) -> El {
    text(says.to_owned()).key(key).wrap().w_full().font(t.font.hint).color(t.p.tone(tone))
}

/// A segmented choice of `options`, as radios keyed `<key>-<value>`: the chosen one filled in the accent's emphasis.
/// A press stores its value with `set`.
pub(super) fn choice(key: &str, label: &str, options: &Options, current: &str, set: fn(&mut Config, &'static str), t: &Theme) -> El {
    let buttons = options.iter().map(|&(value, name)| {
        let on = current == value;
        let option = radio(row().key(format!("{key}-{value}")).label(name).px(t.space.sm).py(t.space.xs), on, value, set)
            .child(text(name).font(t.font.control).color(if on { t.p.on_accent } else { t.p.muted }));
        if on { option.fill(t.p.accent_emphasis) } else { option.hover_fill(t.p.hover) }
    });
    row()
        .key(key)
        .role("radiogroup")
        .label(label)
        .radius(radii::CONTROL)
        .border(size::BORDER, t.p.border)
        .clip_rounded(radii::CONTROL)
        .children(buttons)
}

/// `options` as a row of bordered tiles sharing the width, keyed `<key>-<value>`: the chosen one outlined and named in
/// the accent.
pub(super) fn tiles(key: &str, label: &str, options: &Options, current: &str, set: fn(&mut Config, &'static str), t: &Theme) -> El {
    let buttons = options.iter().map(|&(value, name)| {
        let on = current == value;
        let edge = if on { t.p.accent } else { t.p.border };
        let tile = row()
            .key(format!("{key}-{value}"))
            .label(name)
            .grow(size::FILL)
            .px(t.space.md)
            .py(t.space.sm)
            .center()
            .radius(radii::CONTROL)
            .border(size::BORDER, edge);
        radio(tile, on, value, set).hover_border(t.p.accent).child(text(name).shrink().truncate().font(t.font.control).color(if on {
            t.p.accent
        } else {
            t.p.muted
        }))
    });
    row().key(key).role("radiogroup").label(label).w_full().gap(t.space.sm).children(buttons)
}

fn radio(el: El, on: bool, value: &'static str, set: fn(&mut Config, &'static str)) -> El {
    button(el).role("radio").checked(on).on_press(move |s: &mut State| s.save_settings(|c| set(c, value)))
}

/// A checkbox labelled `label`; a press applies `flip` to the stored settings.
pub(super) fn checkbox(key: &str, label: &str, on: bool, flip: fn(&mut Config), t: &Theme) -> El {
    let mark = el().key("box").size(size::CHECKBOX, size::CHECKBOX).center().radius(radii::CHECKBOX);
    let mark = if on {
        mark.fill(t.p.accent_emphasis).child(glyph(&CHECK, size::CHECKBOX_ICON).color(t.p.on_accent))
    } else {
        mark.border(size::BORDER, t.p.border).fill(t.p.inset)
    };
    button(row().key(key).label(label).w_full().gap(t.space.md).center_y().radius(radii::CONTROL))
        .role("checkbox")
        .checked(on)
        .on_press(move |s: &mut State| s.save_settings(flip))
        .child(text(label.to_owned()).shrink().wrap().font(t.font.control).color(t.p.text))
        .child(el().grow(size::FILL))
        .child(mark)
}

/// Font size: bordered − and + step it within the range Settings stores.
pub(super) fn stepper(c: &Config, t: &Theme) -> El {
    let points = base_size(&c.typography);
    let step =
        |by: i32| move |s: &mut State| s.save_settings(|c| c.typography.font_size = c.typography.font_size.saturating_add_signed(by));
    let edge = t.em(ems::STEP);
    let button_ = |key: &str, label: &str, i| {
        button(row().key(key).label(label).size(edge, edge).center().radius(radii::CONTROL).border(size::BORDER, t.p.border))
            .hover_border(t.p.accent)
            .child(glyph(i, size::META_ICON).color(t.p.muted))
    };
    row()
        .key("font-size")
        .role("group")
        .label("Font size")
        .gap(t.space.sm)
        .center_y()
        .child(button_("font-size-down", "Smaller text", &MINUS).on_press(step(-1)))
        .child(text(format!("{points} pt")).key("value").w(t.em(ems::STEP_VALUE)).align(Align::Center).font(t.font.control).color(t.p.text))
        .child(button_("font-size-up", "Larger text", &PLUS).on_press(step(1)))
}

/// A bordered button showing `shown` that opens `menu` under it, keyed as the menu anchors; `set` draws it in the
/// accent, for a setting that differs from its default.
pub(super) fn picker(label: &str, shown: String, menu: Menu, set: bool, t: &Theme) -> El {
    let (edge, ink) = if set { (t.p.accent, t.p.accent) } else { (t.p.border, t.p.text) };
    button(
        row()
            .key(menu.anchor())
            .label(label)
            .max_w(t.em(ems::PICKER_MAX))
            .px(t.space.xs + t.space.xxs)
            .py(t.space.xs)
            .center_y()
            .radius(radii::CONTROL)
            .fill(t.p.bg)
            .border(size::BORDER, edge),
    )
    .role("combobox")
    .hover_border(t.p.accent)
    .on_press(move |s: &mut State| s.open_menu(menu))
    .child(text(shown).key("value").shrink().truncate().font(t.font.control).color(ink))
}

/// `field`'s text box, `width` wide: Return or focus leaving saves it, Escape puts back what is stored and keeps the
/// dialog open.
pub(super) fn field(s: &State, field: TextSetting, label: &str, placeholder: &str, width: f32, t: &Theme) -> El {
    text_field(s.settings_drafts.edit(field), t.font.control, field.key(), label, placeholder, t)
        .w(width)
        .px(t.space.xs + t.space.xxs)
        .py(t.space.xs)
        .on_edit(move |s: &mut State| s.settings_drafts.edit_mut(field))
        .on_input_change(move |s: &mut State, _tx: &mut Tx| s.setting_typed(field))
        .on_submit(move |s: &mut State, _tx: &mut Tx| s.commit_setting(field))
        .on_input_key(move |s: &mut State, ev, tx: &mut Tx| on_setting_key(s, field, ev, tx))
        .on_focus_change(move |s: &mut State, focused: bool, _tx: &mut Tx| s.setting_focus(field, focused))
}
