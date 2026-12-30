//! A window's geometry: a side pane (a Session window's sidebar, a Todos window's list) in its width range, the main
//! pane's minimum and the resize handle between them, and how a requested width fits a window: a narrow window shrinks
//! the side pane first, and only once it is at its minimum does the main pane give way.

use ccm_domain::backend::settings::SIDEBAR_WIDTH_RANGE;

/// The widths a side pane may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Side {
    pub min: u32,
    pub max: u32,
}

pub const SIDEBAR_MIN: u32 = SIDEBAR_WIDTH_RANGE.0;
pub const SIDEBAR_MAX: u32 = SIDEBAR_WIDTH_RANGE.1;
pub const SIDEBAR: Side = Side { min: SIDEBAR_MIN, max: SIDEBAR_MAX };
/// A Todos window's list, and its width in a new window.
pub const LIST: Side = Side { min: 340, max: 480 };
pub const LIST_DEFAULT: u32 = 400;
/// The narrowest the main pane gets while the side pane can still give way.
pub const MAIN_MIN_W: f32 = 420.0;
/// The handle's hit strip between the panes, and the line drawn down its middle.
pub const HANDLE_W: f32 = 6.0;
pub const HANDLE_LINE: f32 = 1.0;

impl Side {
    /// The widest it may be in a window `window_w` wide (unknown before the first layout).
    pub fn room(self, window_w: Option<f32>) -> u32 {
        let Some(w) = window_w else { return self.max };
        let room = (w - MAIN_MIN_W - HANDLE_W).floor().max(0.0) as u32;
        room.clamp(self.min, self.max)
    }

    /// The width drawn for a requested one.
    pub fn drawn(self, requested: u32, window_w: Option<f32>) -> u32 {
        requested.clamp(self.min, self.room(window_w))
    }

    /// The width a drag asks for: `dx` points from a pane drawn `from` wide, within what the window allows.
    pub fn dragged(self, from: u32, dx: f32, window_w: Option<f32>) -> u32 {
        let wanted = (from as f32 + dx).round().max(0.0) as u32;
        wanted.clamp(self.min, self.room(window_w))
    }

    /// Whether a window `window_w` wide holds both panes at their narrowest.
    pub fn splits(self, window_w: f32) -> bool {
        window_w >= points(self.min) + HANDLE_W + MAIN_MIN_W
    }

    /// The handle's accessible range: the drawn width within the pane's bounds.
    pub fn range(self, width: u32) -> (f64, f64, f64) {
        (f64::from(width), f64::from(self.min), f64::from(self.max))
    }
}

/// A whole-point width as layout takes it.
pub fn points(width: u32) -> f32 {
    width as f32
}
