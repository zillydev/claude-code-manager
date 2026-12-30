//! Images in the transcript: a column of thumbnails under a prompt, in a tool's result or under a reply's prose, each
//! at its own ratio and size up to its height cap, narrowed to the column's width, and never under the 28-point target,
//! bordered and rounded; a press shows it in the lightbox. One still decoding holds a placeholder's room; one that
//! failed shows the missing-image mark.

use crate::WindowShell;
use ccm_domain::backend::transcript::ImageSource;
use rune::{El, SurfaceFit, col, el, row, text};

use super::super::ctx::RowCtx;
use crate::state::transcript::Thumb;
use crate::tokens::glyphs::{ARCHIVE, IMAGE_OFF};
use crate::tokens::transcript::{ARCHIVE_BADGE_ICON, IMAGE_LOADING, IMAGE_MIN, IMAGE_OFF_ICON, capped};
use crate::tokens::{radii, size};
use crate::views::parts::{button, glyph};

/// Which edge of the strip its thumbnails line up on: a prompt's at the right, under its bubble; a reply's at the left.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

/// Short dim label and tooltip for an archived/versioned snapshot (`None` for live images).
pub fn source_note(source: ImageSource) -> Option<(&'static str, &'static str)> {
    match source {
        ImageSource::Live => None,
        ImageSource::Archived => Some(("archived", "Saved snapshot — original file is no longer on disk")),
        ImageSource::Snapshot => Some(("snapshot", "Saved snapshot from this turn — file on disk was later modified")),
    }
}

/// A column of thumbnails lined up on `edge`, or nothing without any. Capped at its widest thumbnail so it hugs
/// its pictures while narrowing with its parent.
pub fn strip(thumbs: &[Thumb], before: usize, key: &str, edge: Edge, max_h: f32, cx: &RowCtx) -> Option<El> {
    let items: Vec<(Thumb, ImageSource)> = thumbs.iter().cloned().map(|t| (t, ImageSource::Live)).collect();
    strip_with_sources(&items, before, key, edge, max_h, cx)
}

/// `strip` carrying each thumbnail's snapshot status, showing a subtle dim note under archived or versioned images.
pub fn strip_with_sources(thumbs: &[(Thumb, ImageSource)], before: usize, key: &str, edge: Edge, max_h: f32, cx: &RowCtx) -> Option<El> {
    if thumbs.is_empty() {
        return None;
    }
    let widest = thumbs.iter().map(|(t, _)| wanted(t, max_h)).fold(IMAGE_MIN, f32::max);
    let items = thumbs.iter().enumerate().map(|(i, (t, source))| {
        let pic = picture_with_source(t, format!("image-{i}"), format!("Image {}", before + i + 1), max_h, *source, cx);
        let Some((word, tip)) = source_note(*source) else { return pic };
        let note = row()
            .key(format!("image-{i}-note"))
            .center_y()
            .gap(cx.t.space.xs)
            .pt(cx.t.space.xxs)
            .help(tip)
            .child(glyph(&ARCHIVE, ARCHIVE_BADGE_ICON).color(cx.t.p.dim))
            .child(text(word).font(cx.t.font.t.mono_chip).color(cx.t.p.dim));
        col().key(format!("slot-{i}")).w_full().items_start().child(pic).child(note)
    });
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
    picture_with_source(t, key, label, max_h, ImageSource::Live, cx)
}

/// `picture` carrying the image's snapshot status into the lightbox when clicked.
pub fn picture_with_source(t: &Thumb, key: String, label: String, max_h: f32, source: ImageSource, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let frame = el().key(key).radius(radii::CONTROL).border(size::BORDER, p.border).min_w(IMAGE_MIN).min_h(IMAGE_MIN);
    match (&t.image, t.size) {
        (Some(pic), Some(px)) if !t.failed => {
            let (id, (w, _)) = (t.id, capped(px, max_h));
            // Inside the border, which it would paint over as the frame's own pixels, and no wider than its cap: a sliver
            // in a frame widened to the 28-point target would otherwise grow past `max_h`.
            let inside = el().w_full().max_w(w).radius(radii::CONTROL - size::BORDER).pixels_fit(pic.0.pixels(), SurfaceFit::Fit);
            let mut btn = button(frame.label(format!("{label}, click to view")))
                .w_full()
                .max_w(wanted(t, max_h))
                .padding(size::BORDER)
                .center()
                .child(inside)
                .on_press(move |s: &mut WindowShell| s.session_mut().open_image_with(id, source));
            if let Some((_, tip)) = source_note(source) {
                btn = btn.help(tip);
            }
            btn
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
