//! The image files a reply names (`PathImage.tsx`): a Markdown image of a local file draws its picture up to
//! `max-h-64` with its path to copy under it, a loading box while the file is read, or why it cannot show; the image
//! paths its paragraphs and list items name (inline code, `file://` links, plain text) draw small thumbnails under the
//! document, only when they read, each opening in the lightbox.

use rune::{El, Tx, col, row, text};
use rune_kit::Markdown;

use super::cards::images::{picture, strip};
use super::ctx::RowCtx;
use crate::state::State;
use crate::state::transcript::{Shot, Shots};
use crate::tokens::glyphs::{COPY, IMAGE_OFF};
use crate::tokens::transcript::{COPY_PATH_ICON, IMAGE_LOADING, IMAGE_OFF_ICON, INLINE_THUMB_MAX_H, THUMB_MAX_H};
use crate::tokens::{radii, size};
use crate::views::parts::{button, glyph};

/// `md` drawing each image `shots` holds as its shot: Markdown is handed the blank picture for each, which its frame
/// replaces, so a loading or missing file draws its chip where a browser would draw a broken image.
pub fn hook(md: Markdown, shots: &Shots, cx: &RowCtx) -> Markdown {
    let (Some(blank), false) = (shots.blank.clone(), shots.images.is_empty()) else { return md };
    let (images, cx) = (shots.clone(), cx.clone());
    md.images(move |_: &str| Some(blank.0.clone())).image_frame(move |el, frame| match images.shot(frame.src) {
        Some(shot) => drawn(shot, frame.alt, &cx),
        None => el,
    })
}

/// The thumbnails of the image paths a document's prose names, under it.
pub fn inline_thumbs(shots: Option<&Shots>, cx: &RowCtx) -> Option<El> {
    strip(&shots?.inline, "inline-images", INLINE_THUMB_MAX_H, cx)
}

fn drawn(shot: &Shot, alt: &str, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let (body, path, why) = match shot {
        Shot::Shown { path, thumb } => {
            let label = if alt.is_empty() { path.clone() } else { alt.to_owned() };
            (Some(picture(thumb, "image".to_owned(), label, THUMB_MAX_H, cx)), path, None)
        }
        Shot::Loading { path } => {
            let room = col().key("loading").size(IMAGE_LOADING.0, IMAGE_LOADING.1).radius(radii::CONTROL);
            (Some(room.border(size::BORDER, p.border).fill(p.surface)), path, None)
        }
        Shot::Missing { path, why } => (None, path, Some(why.as_str())),
    };
    col().w_full().items_start().children(body).child(chip(path, alt, why, cx))
}

/// The path under an image (`mono text-[11px]`, dim): why it is not shown, its alt text, the path and its copy button.
fn chip(path: &str, alt: &str, why: Option<&str>, cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    let mut chip = row().key("path-chip").w_full().items_start().gap(cx.c.chip_x).pt(cx.t.space.xs);
    if let Some(why) = why {
        let said = if why == "too_large" { "image too large ·" } else { "image not found ·" };
        chip = chip.child(glyph(&IMAGE_OFF, IMAGE_OFF_ICON).color(p.dim)).child(text(said).key("why").font(f.mono_chip).color(p.dim));
    }
    if !alt.is_empty() {
        chip = chip.child(text(format!("{alt} ·")).key("alt").font(f.chip).color(p.dim));
    }
    let path_ = text(path.to_owned()).key("path").font(f.mono_chip).color(p.dim).wrap_anywhere().shrink();
    let copied = path.to_owned();
    let copy = button(row().key("copy-path").label("Copy path").help("Copy path").hover_group())
        .child(glyph(&COPY, COPY_PATH_ICON).color(p.dim).group_color(p.accent))
        .on_press(move |_: &mut State, tx: &mut Tx| tx.copy(copied.clone()));
    chip.child(path_.selectable(true).selection_color(p.text_selection)).child(copy)
}
