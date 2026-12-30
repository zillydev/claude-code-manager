//! The image files a reply names: a Markdown image of a local file draws its picture up to `THUMB_MAX_H` with its path
//! to copy under it, a loading box while the file is read, or why it cannot show; the image paths its paragraphs and
//! list items name (inline code, `file://` links, plain text) draw small thumbnails, only when they read, under the
//! top-level block that first names each, each opening in the lightbox.

use crate::WindowShell;
use std::cell::RefCell;

use ccm_domain::backend::transcript::ImageSource;
use rune::{El, Tx, col, row, text};
use rune_kit::Markdown;

use super::cards::images::{Edge, picture_with_source, source_note, strip_with_sources};
use super::ctx::RowCtx;
use crate::state::transcript::{Shot, Shots, Thumb};
use crate::tokens::glyphs::{ARCHIVE, COPY, IMAGE_OFF};
use crate::tokens::transcript::{ARCHIVE_BADGE_ICON, COPY_PATH_ICON, IMAGE_LOADING, IMAGE_OFF_ICON, INLINE_THUMB_MAX_H, THUMB_MAX_H};
use crate::tokens::{radii, size};
use crate::transcript::shots::inline_at;
use crate::transcript::tables::{Part, parts};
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

/// A reply's thumbnails of the image paths its prose names, as its documents draw them in order: each once, under the
/// first top-level block that names it.
pub struct Placing<'a> {
    shots: &'a Shots,
    /// The thumbnails drawn so far, by index in `shots.inline`, in the order drawn.
    drawn: RefCell<Vec<usize>>,
}

impl<'a> Placing<'a> {
    /// `None` when `shots` holds no readable path, so the reply draws as one naming none.
    pub fn new(shots: Option<&'a Shots>) -> Option<Placing<'a>> {
        shots.filter(|s| !s.inline.is_empty()).map(|shots| Placing { shots, drawn: RefCell::default() })
    }

    /// `src` (a document as drawn) in runs of its top-level blocks, each table alone and a run ending after each block
    /// that names a path not drawn yet, with those paths' thumbnails to draw under it.
    pub fn place<'s>(&self, src: &'s str, cx: &RowCtx) -> Vec<(Part<'s>, Option<El>)> {
        let mut drawn = self.drawn.borrow_mut();
        let named: Vec<(usize, usize)> = inline_at(src)
            .into_iter()
            .filter_map(|(at, path)| self.shots.inline.iter().position(|(p, _, _)| *p == path).map(|i| (at, i)))
            .filter(|(_, i)| !drawn.contains(i))
            .collect();
        let ends: Vec<usize> = named.iter().map(|&(at, _)| at).collect();
        let runs = parts(src, &ends);
        runs.into_iter()
            .map(|part| {
                let range = part.at..part.at + part.src.len();
                let under: Vec<usize> = named.iter().filter(|(at, _)| range.contains(at)).map(|&(_, i)| i).collect();
                (part, self.strip(&under, &mut drawn, cx))
            })
            .collect()
    }

    /// The thumbnails no document's block drew, under all of it: a path the reply's whole text names that none of its
    /// pieces' blocks does once its Insight callouts are split out.
    pub fn rest(&self, cx: &RowCtx) -> Option<El> {
        let mut drawn = self.drawn.borrow_mut();
        let rest: Vec<usize> = (0..self.shots.inline.len()).filter(|i| !drawn.contains(i)).collect();
        self.strip(&rest, &mut drawn, cx)
    }

    fn strip(&self, under: &[usize], drawn: &mut Vec<usize>, cx: &RowCtx) -> Option<El> {
        let thumbs: Vec<(Thumb, ImageSource)> =
            under.iter().filter_map(|&i| self.shots.inline.get(i)).map(|(_, t, s)| (t.clone(), *s)).collect();
        let before = drawn.len();
        drawn.extend_from_slice(under);
        strip_with_sources(&thumbs, before, "inline-images", Edge::Start, INLINE_THUMB_MAX_H, cx)
    }
}

fn drawn(shot: &Shot, alt: &str, cx: &RowCtx) -> El {
    let p = cx.t.p;
    let (body, path, why, source) = match shot {
        Shot::Shown { path, thumb, source } => {
            let label = if alt.is_empty() { path.clone() } else { alt.to_owned() };
            (Some(picture_with_source(thumb, "image".to_owned(), label, THUMB_MAX_H, *source, cx)), path, None, *source)
        }
        Shot::Loading { path } => {
            let room = col().key("loading").size(IMAGE_LOADING.0, IMAGE_LOADING.1).radius(radii::CONTROL);
            (Some(room.border(size::BORDER, p.border).fill(p.surface)), path, None, ImageSource::Live)
        }
        Shot::Missing { path, why } => (None, path, Some(why.as_str()), ImageSource::Live),
    };
    col().w_full().items_start().children(body).child(chip(path, alt, why, source, cx))
}

/// The path under an image (`mono text-[11px]`, dim): why it is not shown or its snapshot note, its alt text, the path
/// and its copy button.
fn chip(path: &str, alt: &str, why: Option<&str>, source: ImageSource, cx: &RowCtx) -> El {
    let (f, p) = (&cx.t.font.t, cx.t.p);
    let mut chip = row().key("path-chip").w_full().items_start().gap(cx.c.chip_x).pt(cx.t.space.xs);
    if let Some(why) = why {
        let said = if why == "too_large" { "image too large ·" } else { "image not found ·" };
        chip = chip.child(glyph(&IMAGE_OFF, IMAGE_OFF_ICON).color(p.dim)).child(text(said).key("why").font(f.mono_chip).color(p.dim));
    } else if let Some((word, tip)) = source_note(source) {
        let note = row()
            .key("archived-note")
            .center_y()
            .gap(cx.t.space.xs)
            .help(tip)
            .child(glyph(&ARCHIVE, ARCHIVE_BADGE_ICON).color(p.dim))
            .child(text(format!("{word} ·")).font(f.mono_chip).color(p.dim));
        chip = chip.child(note);
    }
    if !alt.is_empty() {
        chip = chip.child(text(format!("{alt} ·")).key("alt").font(f.chip).color(p.dim));
    }
    let path_ = text(path.to_owned()).key("path").font(f.mono_chip).color(p.dim).wrap_anywhere().shrink();
    let copied = path.to_owned();
    let copy = button(row().key("copy-path").label("Copy path").help("Copy path").hover_group())
        .child(glyph(&COPY, COPY_PATH_ICON).color(p.dim).group_color(p.accent))
        .on_press(move |_: &mut WindowShell, tx: &mut Tx| tx.copy(copied.clone()));
    chip.child(path_.selectable(true).selection_color(p.text_selection)).child(copy)
}
