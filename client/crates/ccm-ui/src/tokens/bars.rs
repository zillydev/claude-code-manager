//! The scroll bars, all on rune-kit's `native` preset, so none fades, glides or widens: each shows whenever its content
//! overflows (whatever the system's "Show scroll bars") and lands every change at once.

use rune_kit::ScrollBarStyle;

use super::Theme;

/// The Tauri app's `::-webkit-scrollbar { width: 8px }`: a classic bar its rounded thumb fills, in a gutter beside the
/// content rather than over it (`parts::hard_scrolling` leaves the room).
pub const CLASSIC_W: f32 = 8.0;

/// The transcript's thumb (`CustomScrollbar.tsx`): `w-2` wide, 2 in from the edge, its track `inset-y-2` from the
/// scroll's ends, and never shorter than 32.
pub const THUMB_W: f32 = 7.0;
pub const THUMB_EDGE: f32 = 2.0;
pub const THUMB_INSET: f32 = 7.0;
pub const THUMB_MIN: f32 = 32.0;

/// A pane's or popover's bar, beside its content.
pub fn classic(t: &Theme) -> ScrollBarStyle {
    ScrollBarStyle::native(t.p.scroll_thumb, t.p.scroll_thumb_hover).webkit_parts(CLASSIC_W, 0.0, 0.0).always_visible()
}

/// The transcript's bar over the right of its rows, which the reading column keeps clear. Its clear border sits on
/// every side of the thumb, so the track's inset and least length take it back.
pub fn transcript(t: &Theme) -> ScrollBarStyle {
    let thumb = ScrollBarStyle::native(t.p.thumb, t.p.thumb_hover).inside().always_visible();
    thumb.webkit_parts(THUMB_W + 2.0 * THUMB_EDGE, THUMB_EDGE, THUMB_INSET - THUMB_EDGE).min_thumb(THUMB_MIN + 2.0 * THUMB_EDGE)
}

/// A diff's bars over its own edges, as rune-kit's DiffView lays them.
pub fn diff(t: &Theme) -> ScrollBarStyle {
    ScrollBarStyle::native(t.p.thumb, t.p.thumb_hover).inside().always_visible()
}

/// A wide table's bar along its bottom (`prose::wide` leaves the room), shown at rest so a cut table reads as one that
/// scrolls.
pub fn table(t: &Theme) -> ScrollBarStyle {
    ScrollBarStyle::native(t.p.thumb, t.p.thumb_hover).horizontal().always_visible()
}
