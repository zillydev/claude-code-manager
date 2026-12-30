//! The header's Open in Zed: one icon button for the open session's folder, or, while its workspace has worktrees open,
//! a split one whose ▾ lists them.

use crate::WindowShell;
use rune::{El, el, row};

use super::header::edged;
use super::parts::{button, glyph};
use crate::list::projects::Folder;
use crate::state::zed::ZedTarget;
use crate::state::{Menu, State};
use crate::tokens::glyphs::ZED;
use crate::tokens::glyphs::chat::CHEVRON_DOWN;
use crate::tokens::{Theme, size};

pub(super) fn control(s: &State, t: &Theme) -> Option<El> {
    let ZedTarget { folder, worktrees } = s.zed_target()?;
    if worktrees.is_empty() {
        let label = format!("Open {} in Zed", s.data().places().show(&folder));
        return Some(edged(opener(&label, folder, t), false, t));
    }
    let open = s.open_menu_kind() == Some(Menu::Zed);
    let ink = if open { t.p.accent } else { t.p.muted };
    let pick = half(Menu::Zed.anchor(), "Open workspace or worktree in Zed", t).px(t.space.xs);
    let pick =
        pick.on_press(|s: &mut WindowShell| s.session_mut().open_menu(Menu::Zed)).child(glyph(&CHEVRON_DOWN, size::META_ICON).color(ink));
    // Short of the control's edges, whose border it would draw over.
    let divider = el().w(size::BORDER).h(height(t) - 2.0 * size::BORDER).fill(t.p.border);
    let split = row().key("header-zed").center_y().child(opener("Open workspace in Zed", folder, t)).child(divider).child(pick);
    Some(edged(split, open, t))
}

fn opener(label: &str, folder: Folder, t: &Theme) -> El {
    half("open-in-zed", label, t)
        .px(t.space.sm)
        .on_press(move |s: &mut WindowShell| s.session_mut().open_in_zed(&folder))
        .child(glyph(&ZED, size::FILTER_ICON).color(t.p.muted))
}

fn half(key: &str, label: &str, t: &Theme) -> El {
    button(row().key(key).label(label).help(label).h(height(t)).center_y())
}

/// As tall as the header's text buttons (`header::bordered`), which an icon alone would not reach.
fn height(t: &Theme) -> f32 {
    t.font.control.line_px() + 2.0 * t.space.xs
}
