//! Where the reader is in the transcript, as the scroll's own reports say: whether it shows its bottom (and so follows
//! it, as Rune's `stick_bottom` does there), the viewport and the rows' laid-out rects (the rows report their whole
//! extent, so the offset is the gap between their tops), and from those which jump buttons mount. Rune reports each
//! only when it changes, and the scroll outlives a session switch, so this mirror is never reset: an invented value
//! would stand until the next change. Rune's geometry handlers have no `Tx`, so a landing the transcript owes (a new
//! session's bottom, a bookmark's message) waits for the next poll.

use std::ops::Range;

use crate::tokens::transcript::{AT_TOP, SCROLLS_PAST};

/// Where an opened transcript lands once its rows draw.
#[derive(Clone, Debug, PartialEq)]
pub enum Land {
    /// The first unread reply, else the newest turn.
    Newest,
    /// The newest turn.
    Bottom,
    /// The turn holding this message uuid, flashed.
    Message(String),
    /// A lane mark's row `key`, flashed; gone, its `message` as `Message` lands.
    Mark { key: String, message: String },
    /// Row `key` (or, gone, the first row of a turn from `turn` on) with its top `at` points below the viewport's.
    Keep { key: String, turn: usize, at: f32 },
}

/// The ↑/↓ buttons mounted over the scroll, each on its own: ↓ while it scrolls and is away from the bottom, ↑ while it
/// scrolls and is away from the top (at the bottom too).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Buttons {
    pub up: bool,
    pub down: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scroll {
    at_bottom: bool,
    /// The scroll viewport's and the rows' laid-out rects, in window points.
    viewport: Option<[f32; 4]>,
    content: Option<[f32; 4]>,
    /// The window's height, which bounds the viewport's before the scroll first lays out.
    window_h: Option<f32>,
    /// The rows the viewport shows.
    shown: Option<Range<usize>>,
}

impl Default for Scroll {
    fn default() -> Scroll {
        Scroll { at_bottom: true, viewport: None, content: None, window_h: None, shown: None }
    }
}

impl Scroll {
    /// How far the rows are scrolled.
    pub fn offset(&self) -> Option<f32> {
        Some(self.viewport?[1] - self.content?[1])
    }

    pub fn viewport(&self) -> Option<[f32; 4]> {
        self.viewport
    }

    /// The viewport's height; before the scroll lays out (a landing in a window that showed no transcript yet), the
    /// window's less the `chrome` above the scroll.
    pub fn viewport_h(&self, chrome: f32) -> Option<f32> {
        self.viewport.map(|v| v[3]).or_else(|| Some(self.window_h? - chrome))
    }

    pub fn first_visible(&self) -> Option<usize> {
        self.shown.as_ref().map(|r| r.start)
    }

    pub fn shown(&self) -> Option<Range<usize>> {
        self.shown.clone()
    }

    /// The list's report of the rows the viewport shows.
    pub fn showing(&mut self, rows: Range<usize>) {
        self.shown = Some(rows);
    }

    pub fn window_at(&mut self, h: f32) {
        self.window_h = Some(h);
    }

    /// The rows' whole laid-out height, estimates for unbuilt rows included.
    pub fn content_h(&self) -> Option<f32> {
        Some(self.content?[3])
    }

    pub fn scrollable(&self) -> bool {
        matches!((self.viewport, self.content), (Some(v), Some(c)) if c[3] > v[3] + SCROLLS_PAST)
    }

    pub fn at_top(&self) -> bool {
        self.offset().is_none_or(|at| at < AT_TOP)
    }

    pub fn at_bottom(&self) -> bool {
        self.at_bottom
    }

    pub fn buttons(&self) -> Buttons {
        let scrollable = self.scrollable();
        Buttons { up: scrollable && !self.at_top(), down: scrollable && !self.at_bottom }
    }

    /// The scroll's report of whether it shows its bottom; true when the buttons changed.
    pub fn bottom(&mut self, at: bool) -> bool {
        let before = self.buttons();
        self.at_bottom = at;
        before != self.buttons()
    }

    /// The viewport laid out at `rect`; true when the buttons or the pane's size (which the lane and the ruler span)
    /// changed.
    pub fn viewport_at(&mut self, rect: [f32; 4]) -> bool {
        let size = |v: [f32; 4]| [v[2], v[3]];
        let before = (self.buttons(), self.viewport.map(size));
        self.viewport = Some(rect);
        before != (self.buttons(), Some(size(rect)))
    }

    /// The rows laid out at `rect` (every scroll frame moves it); true when the buttons changed.
    pub fn content_at(&mut self, rect: [f32; 4]) -> bool {
        let before = self.buttons();
        self.content = Some(rect);
        before != self.buttons()
    }
}
