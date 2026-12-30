//! The ↑/↓ buttons floating at the scroll's bottom right, each mounted only while the reader is away from its end: ↑ to
//! the top, ↓ to the first unread reply and then the newest turn, counting the unread replies on its rim.

use crate::WindowShell;
use rune::{El, Tx, col, row, text};

use super::ctx::{RowCtx, count_label};
use crate::state::transcript::Buttons;
use crate::state::transcript::unread::Unread;
use crate::tokens::glyphs::{ARROW_DOWN, ARROW_UP};
use crate::tokens::transcript::{
    JUMP_BADGE, JUMP_BADGE_HALO, JUMP_BADGE_LEFT, JUMP_BADGE_RISE, JUMP_BOTTOM, JUMP_BUTTON, JUMP_ICON, JUMP_SHADOW,
};
use crate::tokens::{radii, size};
use crate::views::parts::{button, glyph};

/// The buttons `shown`, `right` points in from the scroll's right edge; `None` when neither shows.
pub fn buttons(shown: Buttons, unread: &Unread, right: f32, cx: &RowCtx) -> Option<El> {
    if !shown.up && !shown.down {
        return None;
    }
    let up = shown.up.then(|| {
        jump("jump-top", "Scroll to top", &ARROW_UP, false, cx).on_press(|s: &mut WindowShell, tx: &mut Tx| s.session_mut().jump_top(tx))
    });
    let down = shown.down.then(|| {
        let count = (unread.count > 0).then(|| count_label(unread.count));
        let label = match &count {
            Some(n) if unread.ahead => format!("Jump to unread ({n})"),
            _ => "Scroll to latest".to_owned(),
        };
        jump("jump-latest", &label, &ARROW_DOWN, count.is_some(), cx)
            .children(count.map(|n| badge(n, cx)))
            .on_press(|s: &mut WindowShell, tx: &mut Tx| s.session_mut().jump_latest(tx))
    });
    Some(col().key("transcript-jump").gap(cx.t.space.sm).pin(None, None, Some(right), Some(JUMP_BOTTOM)).children(up).children(down))
}

fn jump(key: &str, label: &str, icon: &'static rune::Icon, lit: bool, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let (edge, ink) = if lit { (p.accent, p.accent) } else { (p.border, p.muted) };
    button(row().key(key).label(label).size(JUMP_BUTTON, JUMP_BUTTON).center().radius(radii::PILL).hover_group())
        .fill(p.surface)
        .border(size::BORDER, edge)
        .hover_border(p.accent)
        .shadow(JUMP_SHADOW.0, JUMP_SHADOW.1, p.shadow_small)
        .child(glyph(icon, JUMP_ICON).color(ink).group_color(p.accent))
}

/// The count over the button's top right rim, in a halo of the background that parts it from the rim.
fn badge(count: String, cx: &RowCtx) -> El {
    let (t, p) = (cx.t, cx.t.p);
    row()
        .key("jump-unread-badge")
        .absolute(JUMP_BADGE_LEFT, -JUMP_BADGE_RISE)
        .min_w(JUMP_BADGE)
        .h(JUMP_BADGE)
        .px(t.space.xxs)
        .center()
        .radius(radii::PILL)
        .fill(p.accent_emphasis)
        .outline(JUMP_BADGE_HALO, size::ZERO, p.bg)
        .child(text(count).font(t.font.badge).color(p.on_accent))
}
