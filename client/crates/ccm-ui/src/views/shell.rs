//! The shell: the sidebar, the handle that resizes it and the main pane, side by side. A collapsed sidebar leaves a
//! rail on the surface whose one button brings it back.

use crate::WindowShell;
use rune::{Cursor, Drag, El, Tx, col, el, row};

use super::parts::tool;
use super::{main_pane, sidebar};
use crate::state::{Split, State};
use crate::tokens::glyphs::EXPAND;
use crate::tokens::layout::{HANDLE_LINE, HANDLE_W};
use crate::tokens::{Theme, size};

pub(super) fn shell(root: &crate::WindowShell, t: &Theme) -> El {
    let s = root.session();
    let shell = row().key("shell").w_full().h_full();
    let shell = if s.sidebar.collapsed {
        shell.child(rail(t)).child(el().w(size::BORDER).h_full().fill(t.p.border))
    } else {
        shell.child(sidebar::sidebar(s, t)).child(handle(s, t))
    };
    shell.child(main_pane::main(root, t))
}

fn rail(t: &Theme) -> El {
    let expand = tool("sidebar-expand", "Show sidebar (⌘B)", &EXPAND, t).on_press(|w: &mut WindowShell| w.session_mut().toggle_sidebar());
    col().key("sidebar-rail").h_full().padding(t.space.xs).fill(t.p.surface).child(expand)
}

/// A strip between the panes, its line the sidebar's right edge over the main canvas: dragging it resizes the sidebar,
/// and the line takes the accent while it drags.
fn handle(s: &State, t: &Theme) -> El {
    split_handle("sidebar-handle", "Resize sidebar", &s.sidebar.split, t)
        .on_drag(|s: &mut WindowShell, drag: &mut Drag, tx: &mut Tx| s.session_mut().drag_handle(drag, tx))
}

/// The strip between a window's side pane and its main pane; the caller moves `split` as it drags.
pub(super) fn split_handle(key: &str, label: &str, split: &Split, t: &Theme) -> El {
    let (value, min, max) = split.range();
    let line = if split.dragging() { t.p.accent } else { t.p.border };
    row()
        .key(key)
        .role("separator")
        .label(label)
        .range_value(value, min, max)
        .w(HANDLE_W)
        .h_full()
        .justify_start()
        .fill(t.p.bg)
        .hover_fill(t.p.hover)
        .cursor(Cursor::ResizeColumn)
        .child(el().w(HANDLE_LINE).h_full().fill(line))
}
