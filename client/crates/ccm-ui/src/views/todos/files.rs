//! A todo's files: its pictures in their own proportions, which a press shows over the window, then every other file by
//! name. A todo with none has no such part until files are dragged over it.

use crate::WindowShell;
use ccm_domain::backend::todos::{TodoAttachment, TodoItem};
use rune::{El, SurfaceFit, col, el, row, text};

use super::super::parts::{button, glyph};
use crate::chat::attach::is_image_path;
use crate::state::TodosState;
use crate::state::todos::Shot;
use crate::tokens::glyphs::IMAGE_OFF;
use crate::tokens::glyphs::chat::PAPERCLIP;
use crate::tokens::{Theme, radii, size};

pub(super) fn files(s: &TodosState, item: &TodoItem, t: &Theme) -> Option<El> {
    if item.attachments.is_empty() && !s.files.over {
        return None;
    }
    let (pictures, others): (Vec<_>, Vec<_>) = item.attachments.iter().partition(|a| is_image_path(a.display_name.as_ref()));
    let pictures = (!pictures.is_empty()).then(|| {
        let line = row().key("todo-pictures").w_full().flex_wrap().gap(t.space.sm);
        line.children(pictures.into_iter().map(|a| picture(s, a, t)))
    });
    let others = others.into_iter().map(|a| {
        let name = text(a.display_name.clone()).key("name").shrink().truncate().font(t.font.item).color(t.p.text);
        let line = row().key(format!("file:{}", a.display_name)).w_full().gap(t.space.sm).center_y();
        line.child(glyph(&PAPERCLIP, size::META_ICON).color(t.p.muted)).child(name)
    });
    let drop = s.files.over.then(|| {
        let says = text("Drop to attach").key("todo-drop").font(t.font.control).color(t.p.muted);
        let zone = row().w_full().h(size::TOOL + t.space.lg).center().radius(radii::MEDIUM).child(says);
        zone.border(size::BORDER, t.p.accent).border_dash(size::DASH.0, size::DASH.1)
    });
    Some(col().key("todo-files").w_full().px(t.space.sm).gap(t.space.sm).children(pictures).children(others).children(drop))
}

/// How wide a picture `px` big draws at its height.
fn width([w, h]: [u32; 2]) -> f32 {
    let (least, most) = size::TODO_THUMB_W;
    (size::TODO_THUMB_H * w as f32 / h.max(1) as f32).clamp(least, most)
}

fn picture(s: &TodosState, a: &TodoAttachment, t: &Theme) -> El {
    let frame = |w: f32| {
        let frame = row().key(format!("file:{}", a.display_name)).size(w, size::TODO_THUMB_H).center().help(a.display_name.clone());
        frame.radius(radii::MEDIUM).border(size::BORDER, t.p.border).fill(t.p.inset)
    };
    let thumb = s.files.thumb(&a.name);
    // One still decoding would change under a frame already drawn, so it is drawn once its size is known.
    if let Some((px, pic)) = thumb.as_ref().filter(|thumb| !thumb.failed).and_then(|thumb| Some((thumb.size?, thumb.image.clone()?))) {
        let w = width(px);
        let inside = el().key("picture").size(w - 2.0 * size::BORDER, size::TODO_THUMB_H - 2.0 * size::BORDER);
        let inside = inside.radius(radii::MEDIUM - size::BORDER).pixels_fit(pic.0.pixels(), SurfaceFit::Fill);
        let name = a.name.clone();
        return button(frame(w).label(format!("{}, press to view", a.display_name)))
            .hover_border(t.p.accent)
            .focus_border(t.p.accent)
            .on_press(move |w: &mut WindowShell| w.todos_mut().files.open(&name))
            .child(inside);
    }
    let blank = frame(size::TODO_THUMB_H).role("image");
    if matches!(s.files.shot(&a.name), Some(Shot::Failed(_))) || thumb.is_some_and(|thumb| thumb.failed) {
        return blank.label(format!("{} can’t be shown", a.display_name)).child(glyph(&IMAGE_OFF, size::TOOL_ICON).color(t.p.muted));
    }
    blank.label(a.display_name.clone())
}
