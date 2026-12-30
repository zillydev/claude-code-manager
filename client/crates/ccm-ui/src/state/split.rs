//! A side pane's width in one window: what was asked for, what the window leaves it, and the drag on its handle.

use rune::{Drag, Phase};

use crate::tokens::layout::Side;

#[derive(Clone, Copy, Debug)]
pub struct Split {
    side: Side,
    requested: u32,
    /// The window's width once laid out.
    window_w: Option<f32>,
    /// While the handle drags: the width drawn when it was pressed, which the drag moves from, and the width asked for
    /// then (wider than drawn in a narrow window), which a drag that never moves the edge keeps.
    drag_from: Option<(u32, u32)>,
}

impl Split {
    pub fn new(side: Side, requested: u32) -> Split {
        Split { side, requested: requested.clamp(side.min, side.max), window_w: None, drag_from: None }
    }

    /// The width drawn in the window as last laid out.
    pub fn width(&self) -> u32 {
        self.side.drawn(self.requested, self.window_w)
    }

    pub fn requested(&self) -> u32 {
        self.requested
    }

    pub fn request(&mut self, width: u32) {
        self.requested = width;
    }

    pub fn window_w(&self) -> Option<f32> {
        self.window_w
    }

    /// Whether the window's width changed.
    pub fn window_at(&mut self, w: f32) -> bool {
        self.window_w.replace(w) != Some(w)
    }

    pub fn dragging(&self) -> bool {
        self.drag_from.is_some()
    }

    /// Whether the window holds both panes; a window not laid out yet is taken for one that does.
    pub fn both(&self) -> bool {
        self.window_w.is_none_or(|w| self.side.splits(w))
    }

    /// One phase of a drag on the handle. A cancelled drag, or one that leaves the edge where it was, puts back the width
    /// asked for before it.
    pub fn drag(&mut self, drag: &Drag) {
        match drag.phase {
            Phase::Down => self.drag_from = Some((self.width(), self.requested)),
            Phase::Move => {
                if let Some((drawn, asked)) = self.drag_from {
                    let to = self.side.dragged(drawn, drag.dx, self.window_w);
                    self.requested = if to == drawn { asked } else { to };
                }
            }
            Phase::Up => {
                if let Some((_, asked)) = self.drag_from.take()
                    && drag.cancelled()
                {
                    self.requested = asked;
                }
            }
        }
    }

    pub fn range(&self) -> (f64, f64, f64) {
        self.side.range(self.width())
    }
}
