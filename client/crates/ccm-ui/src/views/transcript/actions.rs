//! A prompt's, a reply's or a slash command's hover actions: ⋯ opening Fork from here, Bookmark and Copy as image, how
//! the last copy went (`image copied ✓`, `copy failed`), and `copy id`. Pinned out of the head's flow in a slot that
//! keeps the strip's height at rest too, so hiding them moves nothing and the head's gap sits under them; they draw at
//! the row's live hover opacity, and an element at none takes no press. They show whole, and take keyboard focus, only
//! while their menu is open, their fork or copy runs, or a copy's outcome or `copied ✓` shows.

use crate::WindowShell;
use rune::{El, Tx, el, row, text};

use super::ctx::RowCtx;
use crate::state::State;
use crate::state::row_menu::MenuAnchor;
use crate::state::transcript::Row;
use crate::state::turn_menu::more_key;
use crate::tokens::glyphs::MORE;
use crate::tokens::transcript::ELLIPSIS_ICON;
use crate::tokens::{opacity, radii, size};
use crate::views::parts::{button, glyph, small_button};

/// What decides how row `row`'s actions draw beyond the row itself, for its memo's version.
pub fn chrome(s: &State, row: &str) -> (bool, bool, Option<bool>, bool) {
    let menu = s.turn_menu().is_some_and(|m| m.row == row && m.anchor == MenuAnchor::More);
    let busy = s.forking(row) || s.capturing_row(row);
    (menu, busy, s.captured(row).map(Result::is_ok), s.id_copied(row))
}

/// Row `row`'s actions, when its turn has them (`transcript::acts`).
pub fn actions(s: &State, row_: &Row, cx: &RowCtx) -> Option<El> {
    let live = s.transcript_view().hover(&row_.key)?;
    let uuid = s.acting_turn(&row_.key)?.uuid.clone();
    let (menu, busy, outcome, copied) = chrome(s, &row_.key);
    let p = cx.t.p;
    let pad = cx.t.space.xs + cx.t.space.xxs;
    let mut more = button(
        row()
            .key(more_key(&row_.key))
            .label("Message actions")
            .help("Message actions")
            .px(pad)
            .py(cx.t.space.xxs)
            .center_y()
            .radius(radii::CONTROL)
            .border(size::BORDER, p.border)
            .hover_group(),
    )
    .child(glyph(&MORE, ELLIPSIS_ICON).color(p.muted).group_color(p.accent));
    if busy {
        more = more.opacity(opacity::DISABLED_SOFT);
    } else {
        // The row's body outlives a width change, so the menu reads the column's width when it opens.
        let (key, dark) = (row_.key.clone(), p.dark);
        more = more
            .hover_border(p.accent)
            .on_press(move |s: &mut WindowShell| s.session_mut().open_turn_menu(key.clone(), MenuAnchor::More, dark));
    }
    let status = s.captured(&row_.key).map(|went| match went {
        Ok(()) => text("image copied ✓").key("capture-status").font(cx.t.font.caption).color(p.muted),
        Err(why) => text("copy failed").key("capture-status").help(why.clone()).font(cx.t.font.caption).color(p.danger),
    });
    let key = row_.key.clone();
    let mut copy = small_button("copy-id", if copied { "copied ✓" } else { "copy id" }, &format!("Copy message id: {uuid}"), &cx.t)
        .on_press(move |s: &mut WindowShell, tx: &mut Tx| s.session_mut().copy_message_id(&key, tx));
    let held = menu || busy || outcome.is_some() || copied;
    if !held {
        // Shown only by the pointer's hover, which runs no view: out of the Tab order and Rune's focus rescue, so no
        // key ever reaches a button the reader cannot see.
        (more, copy) = (more.focusable(false), copy.focusable(false));
    }
    let strip = row().key("actions").gap(cx.t.space.sm).center_y().child(more).children(status).child(copy);
    Some(if held { strip } else { strip.live_opacity(live) })
}

/// Which side of its slot the actions hang from: a prompt's sit left of its time, a reply's after its `⚑`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Hang {
    Left,
    Right,
}

/// A zero-width slot in a head's row as tall as the strip, holding `actions` (when shown) pinned out of flow from its
/// top, hanging `hang` of it.
pub fn slot(actions: Option<El>, hang: Hang, cx: &RowCtx) -> El {
    let slot = el().key("actions-slot").w(size::ZERO).min_h(strip_h(cx)).self_stretch();
    let Some(a) = actions else { return slot };
    slot.child(match hang {
        Hang::Left => a.pin(None, Some(size::ZERO), Some(size::ZERO), None),
        Hang::Right => a.pin(Some(cx.t.space.sm), Some(size::ZERO), None, None),
    })
}

/// The strip's height: its taller bordered button, `copy id` or ⋯, at their shared padding.
fn strip_h(cx: &RowCtx) -> f32 {
    cx.t.small_control_h(cx.t.font.caption.line_px().max(ELLIPSIS_ICON))
}
