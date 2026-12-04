//! The ↑/↓ buttons floating at the scroll's bottom right: ↓ (to the newest turn, following it again) while the reader
//! is away from the bottom, and ↑ (to the very top) above it while they are away from the top too. Each is mounted only
//! then, never drawn transparent.

use rune::{El, Tx, col, row};

use super::ctx::RowCtx;
use crate::state::State;
use crate::state::transcript::Buttons;
use crate::tokens::glyphs::{ARROW_DOWN, ARROW_UP};
use crate::tokens::transcript::{JUMP_BOTTOM, JUMP_BUTTON, JUMP_ICON, JUMP_SHADOW};
use crate::tokens::{radii, size};
use crate::views::parts::{button, glyph};

/// The buttons `shown`, `right` points in from the scroll's right edge; `None` when neither shows.
pub fn buttons(shown: Buttons, right: f32, cx: &RowCtx) -> Option<El> {
    if !shown.down {
        return None;
    }
    let mut stack = col().key("transcript-jump").gap(cx.t.space.sm).pin(None, None, Some(right), Some(JUMP_BOTTOM));
    if shown.up {
        stack = stack.child(jump("jump-top", "Scroll to top", &ARROW_UP, cx).on_press_tx(|s: &mut State, tx: &mut Tx| s.jump_top(tx)));
    }
    Some(stack.child(jump("jump-latest", "Scroll to latest", &ARROW_DOWN, cx).on_press_tx(|s: &mut State, tx: &mut Tx| s.jump_latest(tx))))
}

fn jump(key: &str, label: &str, icon: &'static rune::Icon, cx: &RowCtx) -> El {
    let p = cx.t.p;
    button(row().key(key).label(label).size(JUMP_BUTTON, JUMP_BUTTON).center().radius(radii::PILL).hover_group())
        .fill(p.surface)
        .border(size::BORDER, p.border)
        .hover_border(p.accent)
        .shadow(JUMP_SHADOW.0, JUMP_SHADOW.1, p.shadow_small)
        .child(glyph(icon, JUMP_ICON).color(p.muted).group_color(p.accent))
}
