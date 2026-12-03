//! The shell: the sidebar, the handle that resizes it and the main pane, side by side. A collapsed sidebar leaves a
//! rail on the surface whose one button brings it back.

use rune::{Cursor, Drag, El, Tx, col, el, row};

use super::parts::tool;
use super::{main_pane, sidebar};
use crate::state::State;
use crate::tokens::glyphs::EXPAND;
use crate::tokens::layout::{HANDLE_LINE, HANDLE_W, handle_range};
use crate::tokens::{Theme, size};

pub(super) fn shell(s: &State, t: &Theme) -> El {
    let shell = row().key("shell").w_full().h_full();
    let shell = if s.sidebar.collapsed {
        shell.child(rail(t)).child(el().w(size::BORDER).h_full().fill(t.p.border))
    } else {
        shell.child(sidebar::sidebar(s, t)).child(handle(s, t))
    };
    shell.child(main_pane::main(s, t))
}

fn rail(t: &Theme) -> El {
    let expand = tool("sidebar-expand", "Show sidebar (⌘B)", &EXPAND, t).on_press(State::toggle_sidebar);
    col().key("sidebar-rail").h_full().padding(t.space.xs).fill(t.p.surface).child(expand)
}

/// A strip between the panes, its line the sidebar's right edge over the main canvas: dragging it resizes the sidebar,
/// and the line takes the accent while it drags.
fn handle(s: &State, t: &Theme) -> El {
    let (value, min, max) = handle_range(s.sidebar.width());
    let line = if s.sidebar.dragging() { t.p.accent } else { t.p.border };
    row()
        .key("sidebar-handle")
        .role("separator")
        .label("Resize sidebar")
        .range_value(value, min, max)
        .w(HANDLE_W)
        .h_full()
        .justify_start()
        .fill(t.p.bg)
        .hover_fill(t.p.hover)
        .cursor(Cursor::ResizeColumn)
        .on_drag(|s: &mut State, drag: &mut Drag, tx: &mut Tx| s.drag_handle(drag, tx))
        .child(el().w(HANDLE_LINE).h_full().fill(line))
}
