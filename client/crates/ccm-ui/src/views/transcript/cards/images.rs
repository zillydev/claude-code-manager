//! Images in the transcript: a column of thumbnails under a prompt, in a tool's result or under a reply's prose, each
//! at its own ratio and size up to its height cap, narrowed to the column's width, and never under the 28-point target,
//! bordered and rounded; a press shows it in the lightbox. One still decoding holds a placeholder's room; one that
//! failed shows the missing-image mark.

use rune::{El, SurfaceFit, col, el};

use super::super::ctx::RowCtx;
use crate::state::State;
use crate::state::transcript::Thumb;
use crate::tokens::glyphs::IMAGE_OFF;
use crate::tokens::transcript::{IMAGE_LOADING, IMAGE_MIN, IMAGE_OFF_ICON, capped};
use crate::tokens::{radii, size};
use crate::views::parts::{button, glyph};

/// Which edge of the strip its thumbnails line up on: a prompt's at the right, under its bubble; a reply's at the left.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

/// A column of thumbnails lined up on `edge`, or nothing without any. Capped at its widest thumbnail so it hugs
/// its pictures while narrowing with its parent.
pub fn strip(thumbs: &[Thumb], before: usize, key: &str, edge: Edge, max_h: f32, cx: &RowCtx) -> Option<El> {
    if thumbs.is_empty() {
        return None;
    }
    let widest = thumbs.iter().map(|t| wanted(t, max_h)).fold(IMAGE_MIN, f32::max);
    let items = thumbs.iter().enumerate().map(|(i, t)| picture(t, format!("image-{i}"), format!("Image {}", before + i + 1), max_h, cx));
    let column = col().key(key).w_full().max_w(widest);
    let column = match edge {
        Edge::Start => column.items_start(),
        Edge::End => column.items_end(),
    };
    Some(column.gap(cx.t.space.sm).pt(cx.t.space.sm).children(items))
}

/// One image keyed `key`, named `label` (`…, click to view`), up to `max_h` tall: its picture inside the frame's border,
/// as wide as its parent lets it up to its own capped width, its height from its ratio.
pub fn picture(t: &Thumb, key: String, label: String, max_h: f32, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let frame = el().key(key).radius(radii::CONTROL).border(size::BORDER, p.border).min_w(IMAGE_MIN).min_h(IMAGE_MIN);
    match (&t.image, t.size) {
        (Some(pic), Some(px)) if !t.failed => {
            let (id, (w, _)) = (t.id, capped(px, max_h));
            // Inside the border, which it would paint over as the frame's own pixels, and no wider than its cap: a sliver
            // in a frame widened to the 28-point target would otherwise grow past `max_h`.
            let inside = el().w_full().max_w(w).radius(radii::CONTROL - size::BORDER).pixels_fit(pic.0.pixels(), SurfaceFit::Fit);
            button(frame.label(format!("{label}, click to view")))
                .w_full()
                .max_w(wanted(t, max_h))
                .padding(size::BORDER)
                .center()
                .child(inside)
                .on_press(move |s: &mut State| s.open_image(id))
        }
        _ if t.failed => frame
            .label("An image that could not be read")
            .size(IMAGE_MIN, IMAGE_MIN)
            .center()
            .child(glyph(&IMAGE_OFF, IMAGE_OFF_ICON).color(p.muted)),
        _ => frame.label("An image, loading").size(IMAGE_LOADING.0, IMAGE_LOADING.1).fill(p.surface),
    }
}

/// The width `t`'s frame takes where its parent has room: its picture at its size capped `max_h` tall in the border, or
/// its placeholder's.
fn wanted(t: &Thumb, max_h: f32) -> f32 {
    match (&t.image, t.size) {
        (Some(_), Some(px)) if !t.failed => capped(px, max_h).0 + 2.0 * size::BORDER,
        _ if t.failed => IMAGE_MIN,
        _ => IMAGE_LOADING.0,
    }
}
