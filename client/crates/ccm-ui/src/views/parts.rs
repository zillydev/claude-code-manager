//! Small pieces the views share.

use rune::{El, row, text};

use crate::tokens::{Palette, Tone, font, radii, size, spacing};

/// A labelled button that leaves keyboard focus where it was.
pub(super) fn button(key: &str, label: &str, p: Palette) -> El {
    row()
        .key(key)
        .label(label)
        .keyboard_focus_only()
        .px(spacing::MD)
        .py(spacing::XS)
        .radius(radii::CONTROL)
        .fill(p.control)
        .child(text(label.to_owned()).font(font::LABEL).color(p.text))
}

/// A one-line notice across the window, its text in `tone`.
pub(super) fn notice(key: &str, message: &str, tone: Tone, p: Palette) -> El {
    row()
        .key(key)
        .role("status")
        .w_full()
        .px(spacing::MD)
        .py(spacing::SM)
        .radius(radii::CARD)
        .fill(p.card)
        .border(size::BORDER, p.border)
        .child(text(message.to_owned()).key("text").wrap().shrink().font(font::BODY).color(p.tone(tone)))
}
