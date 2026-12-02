//! The windows this one opened, each with a button that brings it forward.

use rune::{El, col, row, text};

use crate::state::State;
use crate::tokens::{Palette, font, spacing};

pub(super) fn opened(s: &State, p: Palette) -> El {
    col().key("opened-windows").w_full().gap(spacing::XS).children(s.opened().iter().map(|w| {
        let key = w.key.clone();
        let focused = s.focused() == Some(&w.key);
        let label = if focused { format!("{} (focus requested)", w.key) } else { w.key.to_string() };
        row()
            .key(format!("window-{}", w.key.nonce()))
            .gap(spacing::SM)
            .center_y()
            .child(text(label).key("label").font(font::CAPTION).color(p.text))
            .child(super::parts::button(&format!("focus-{}", w.key.nonce()), "Focus", p).on_press(move |s: &mut State| {
                s.focus_window(&key);
            }))
    }))
}
