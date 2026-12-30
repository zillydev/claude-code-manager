//! Settings' controls: a labelled row, a segmented choice, a row of
//! tiles, checkboxes, a number's stepper, a picker that opens a drawn menu, and a text field saved on Return or
//! blur. Each press saves the whole document at once.

use crate::WindowShell;
use ccm_domain::backend::settings::Config;
use rune::{Align, El, Tx, el, row, text};

use super::super::parts::{button, field as text_field, glyph};
use crate::state::settings::on_setting_key;
use crate::state::{Menu, State, TextSetting};
use crate::tokens::glyphs::{CHECK, MINUS, PLUS};
use crate::tokens::{Theme, Tone, ems, radii, size};

/// One of a choice's options: its stored value and its name.
pub(super) type Options = [(&'static str, &'static str)];

/// A setting's label on the left and its control on the right.
pub(super) fn labelled(label: &str, control: El, t: &Theme) -> El {
    row()
        .w_full()
        .gap(t.space.md)
        .center_y()
        .child(text(label.to_owned()).font(t.font.control).color(t.p.text))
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
    button(el).role("radio").checked(on).on_press(move |s: &mut WindowShell| s.session_mut().save_settings(|c| set(c, value)))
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
        .on_press(move |s: &mut WindowShell| s.session_mut().save_settings(flip))
        .child(text(label.to_owned()).shrink().wrap().font(t.font.control).color(t.p.text))
        .child(el().grow(size::FILL))
        .child(mark)
}

/// A number Settings stores: bordered − and + labelled `less` and `more` apply `step` with −1 and 1 (the save clamps it
/// to its range), around `shown`, `value_w` wide.
pub(super) struct Stepper {
    pub key: &'static str,
    pub label: &'static str,
    pub less: &'static str,
    pub more: &'static str,
    pub shown: String,
    pub value_w: f32,
    pub step: fn(&mut Config, i32),
}

pub(super) fn stepper(spec: Stepper, t: &Theme) -> El {
    let Stepper { key, label, less, more, shown, value_w, step } = spec;
    let by = move |by: i32| move |s: &mut WindowShell| s.session_mut().save_settings(|c| step(c, by));
    let edge = t.em(ems::STEP);
    let button_ = |key: String, label: &str, i| {
        button(row().key(key).label(label).size(edge, edge).center().radius(radii::CONTROL).border(size::BORDER, t.p.border))
            .hover_border(t.p.accent)
            .child(glyph(i, size::META_ICON).color(t.p.muted))
    };
    row()
        .key(key)
        .role("group")
        .label(label)
        .gap(t.space.sm)
        .center_y()
        .child(button_(format!("{key}-down"), less, &MINUS).on_press(by(-1)))
        .child(text(shown).key("value").w(value_w).align(Align::Center).font(t.font.control).color(t.p.text))
        .child(button_(format!("{key}-up"), more, &PLUS).on_press(by(1)))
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
    .on_press(move |s: &mut WindowShell| s.session_mut().open_menu(menu))
    .child(text(shown).key("value").shrink().truncate().font(t.font.control).color(ink))
}

/// `field`'s text box, `width` wide: Return or focus leaving saves it, Escape puts back what is stored and keeps the
/// dialog open.
pub(super) fn field(s: &State, field: TextSetting, label: &str, placeholder: &str, width: f32, t: &Theme) -> El {
    text_field(s.settings_drafts.edit(field), t.font.control, field.key(), label, placeholder, t)
        .w(width)
        .px(t.space.xs + t.space.xxs)
        .py(t.space.xs)
        .on_edit(move |s: &mut WindowShell| s.session_mut().settings_drafts.edit_mut(field))
        .on_input_change(move |s: &mut WindowShell, _tx: &mut Tx| s.session_mut().setting_typed(field))
        .on_submit(move |s: &mut WindowShell, _tx: &mut Tx| s.session_mut().commit_setting(field))
        .on_input_key(move |s: &mut WindowShell, ev, tx: &mut Tx| on_setting_key(s.session_mut(), field, ev, tx))
        .on_focus_change(move |s: &mut WindowShell, focused: bool, _tx: &mut Tx| s.session_mut().setting_focus(field, focused))
}
