//! The shell's geometry: the sidebar's width range (Settings' `SIDEBAR_WIDTH_RANGE`), the main pane's minimum and the
//! resize handle between them, and how a requested sidebar width fits a window: a narrow window shrinks the sidebar
//! first, and only once it is at its minimum does the main pane give way.

use ccm_domain::backend::settings::SIDEBAR_WIDTH_RANGE;

pub const SIDEBAR_MIN: u32 = SIDEBAR_WIDTH_RANGE.0;
pub const SIDEBAR_MAX: u32 = SIDEBAR_WIDTH_RANGE.1;
/// The narrowest the main pane gets while the sidebar can still give way.
pub const MAIN_MIN_W: f32 = 420.0;
/// The handle's hit strip between the panes, and the line drawn down its middle.
pub const HANDLE_W: f32 = 6.0;
pub const HANDLE_LINE: f32 = 1.0;

/// The widest the sidebar may be in a window `window_w` wide (unknown before the first layout).
pub fn sidebar_room(window_w: Option<f32>) -> u32 {
    let Some(w) = window_w else { return SIDEBAR_MAX };
    let room = (w - MAIN_MIN_W - HANDLE_W).floor().max(0.0) as u32;
    room.clamp(SIDEBAR_MIN, SIDEBAR_MAX)
}

/// The width drawn for a requested one.
pub fn sidebar_drawn(requested: u32, window_w: Option<f32>) -> u32 {
    requested.clamp(SIDEBAR_MIN, sidebar_room(window_w))
}

/// The width a drag asks for: `dx` points from a sidebar drawn `from` wide, within what the window allows.
pub fn sidebar_dragged(from: u32, dx: f32, window_w: Option<f32>) -> u32 {
    let wanted = (from as f32 + dx).round().max(0.0) as u32;
    wanted.clamp(SIDEBAR_MIN, sidebar_room(window_w))
}

/// A whole-point width as layout takes it.
pub fn points(width: u32) -> f32 {
    width as f32
}

/// The handle's accessible range: the drawn width within the sidebar's bounds.
pub fn handle_range(width: u32) -> (f64, f64, f64) {
    (f64::from(width), f64::from(SIDEBAR_MIN), f64::from(SIDEBAR_MAX))
}
