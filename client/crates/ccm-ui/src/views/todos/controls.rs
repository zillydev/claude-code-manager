//! The buttons a todo's surfaces share: one filled in the accent for what each surface is for, a neutral one beside it,
//! and quiet ones that show a fill only under the pointer.

use rune::{El, Icon, row, text};

use super::super::parts::{button, glyph};
use crate::tokens::{Theme, Tone, radii, size};

fn shape(key: &str, label: &str, t: &Theme) -> El {
    let shape = row().key(key).label(label).h(size::TOOL).px(t.space.md - t.space.xxs).gap(t.space.xs).center_y().radius(radii::CONTROL);
    button(shape).preserve_focus_on_press(true)
}

/// The one filled button of its surface; `keys` are the chord it stands for.
pub(in crate::views) fn primary(key: &str, label: &str, icon: Option<&'static Icon>, says: &str, keys: Option<&str>, t: &Theme) -> El {
    let ink = t.p.on_accent;
    shape(key, label, t)
        .fill(t.p.accent_emphasis)
        .hover_fill(t.p.accent_emphasis_hover)
        .children(icon.map(|i| glyph(i, size::META_ICON).color(ink)))
        .child(text(says.to_owned()).key("value").font(t.font.control_strong).color(ink))
        .children(keys.map(|keys| text(keys.to_owned()).key("keys").font(t.font.control).color(ink)))
}

/// A plain filled button, the safe choice beside a primary or a destructive one.
pub(in crate::views) fn neutral(key: &str, label: &str, says: &str, t: &Theme) -> El {
    let b = shape(key, label, t).fill(t.p.highlight).hover_fill(t.p.border);
    b.child(text(says.to_owned()).key("value").font(t.font.control_strong).color(t.p.text))
}

/// Text that acts, filled only under the pointer.
pub(in crate::views) fn quiet(key: &str, label: &str, says: &str, tone: Tone, t: &Theme) -> El {
    let b = shape(key, label, t).px(t.space.sm).hover_fill(t.p.hover);
    b.child(text(says.to_owned()).key("value").font(t.font.control).color(t.p.tone(tone)))
}

/// A button's edge while ↵ takes it though another is the surface's default.
pub(in crate::views) fn lit(b: El, on: bool, t: &Theme) -> El {
    b.border(size::BORDER, if on { t.p.accent } else { t.p.clear })
}
