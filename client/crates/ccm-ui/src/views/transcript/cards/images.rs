//! Images in the transcript (`InlineImage.tsx`): a column of thumbnails under a prompt, in a tool's result or under a
//! reply's prose, each at its own size up to its cap and never under the 28-point target, bordered and rounded; a press
//! shows it in the lightbox. One still decoding holds a placeholder's room; one that failed shows the missing-image mark.

use rune::{El, SurfaceFit, col, el};

use super::super::ctx::RowCtx;
use crate::state::State;
use crate::state::transcript::Thumb;
use crate::tokens::glyphs::IMAGE_OFF;
use crate::tokens::transcript::{IMAGE_LOADING, IMAGE_MIN, IMAGE_OFF_ICON, capped};
use crate::tokens::{radii, size};
use crate::views::parts::{button, glyph};

/// The thumbnails of `thumbs` in a column keyed `key`, each up to `max_h` tall, or nothing without any.
pub fn strip(thumbs: &[Thumb], key: &str, max_h: f32, cx: &RowCtx) -> Option<El> {
    if thumbs.is_empty() {
        return None;
    }
    let items = thumbs.iter().enumerate().map(|(i, t)| picture(t, format!("image-{i}"), format!("Image {}", i + 1), max_h, cx));
    Some(col().key(key).items_start().gap(cx.t.space.sm).pt(cx.t.space.sm).children(items))
}

/// One image keyed `key`, named `label` (`…, click to view`), up to `max_h` tall: its picture inside the frame's border.
pub fn picture(t: &Thumb, key: String, label: String, max_h: f32, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let frame = el().key(key).radius(radii::CONTROL).border(size::BORDER, p.border).min_w(IMAGE_MIN).min_h(IMAGE_MIN);
    match (&t.image, t.size) {
        (Some(pic), Some(px)) if !t.failed => {
            let ((w, h), id, edge) = (capped(px, max_h), t.id, size::BORDER + size::BORDER);
            let (fw, fh) = (w + edge, h + edge);
            // The picture sits inside the border, which it would paint over as the frame's own pixels.
            let inside = el().w_full().h_full().radius(radii::CONTROL - size::BORDER).pixels_fit(pic.0.pixels(), SurfaceFit::Fit);
            button(frame.label(format!("{label}, click to view")))
                .padding(size::BORDER)
                .aspect_fit(fw / fh)
                .max_w(fw)
                .max_h(fh)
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
