//! An image over the whole window, a transcript's or a todo's: dark scrim, zoomable and pannable image stage, top-left dimensions badge
//! at Fit, top-right close button, and a floating bottom zoom pill (`−`, `%`, `+`, `Fit`, `1:1`). Supports trackpad
//! pinch, two-finger double-tap, wheel/⌘+wheel zoom, two-finger trackpad pan, drag-to-pan, double-click toggle,
//! keyboard zoom/pan shortcuts, and Escape or dark-scrim click to close.

use crate::WindowShell;
use ccm_domain::backend::transcript::ImageSource;
use rune::image::Image;
use rune::{Cursor, Cx, El, Icon, ImageFilter, SurfaceFit, Tx, el, row, text};

use super::cards::images::source_note;
use crate::state::{Lightbox, LightboxLayout, State};
use crate::tokens::glyphs::{ARCHIVE, CLOSE, MINUS, PLUS};
use crate::tokens::transcript::{
    ARCHIVE_BADGE_ICON, LIGHTBOX_CLOSE, LIGHTBOX_CLOSE_ICON, LIGHTBOX_INSET, LIGHTBOX_PILL_BTN, LIGHTBOX_PILL_DIV_H, LIGHTBOX_PILL_H,
    LIGHTBOX_PILL_ICON, LIGHTBOX_PILL_PCT_W, LIGHTBOX_SHADOW,
};
use crate::tokens::{Theme, opacity, radii, size};
use crate::views::parts::{button, glyph};

/// The lightbox showing image `id` (with its snapshot status `source`), or nothing when the transcript no longer holds it.
pub fn lightbox(s: &State, id: u64, source: ImageSource, cx: &Cx<WindowShell>, t: &Theme) -> Option<El> {
    over_window(s.transcript_view().images.get(id)?, source, &s.lightbox, cx, t)
}

/// `image` over any window, zoomed and panned as `zoom` has it; nothing until it has decoded.
pub fn over_window(image: &Image, source: ImageSource, zoom: &Lightbox, cx: &Cx<WindowShell>, t: &Theme) -> Option<El> {
    let px = image.size()?;
    let (vp_w, vp_h) = cx.window_size();
    let layout = zoom.layout([vp_w, vp_h], px, cx.env().scale);

    let cursor = if !layout.pannable {
        Cursor::Default
    } else if zoom.dragging() {
        Cursor::Grabbing
    } else {
        Cursor::Grab
    };
    let filter = if layout.nearest { ImageFilter::Nearest } else { ImageFilter::Linear };

    let picture = el()
        .key("lightbox-image")
        .role("image")
        .label("Image")
        .absolute(layout.pos[0], layout.pos[1])
        .size(layout.draw[0], layout.draw[1])
        .radius(radii::CONTROL)
        .shadow(LIGHTBOX_SHADOW.0, LIGHTBOX_SHADOW.1, t.p.shadow_deep)
        .pixels_fit(image.pixels(), SurfaceFit::Fit)
        .image_filter(filter)
        .cursor(cursor)
        .on_drag(|w: &mut WindowShell, d, tx: &mut rune::Tx| w.lightbox_drag(d, tx))
        .on_double_press(|s: &mut WindowShell, tx: &mut Tx| s.lightbox_double_press(tx));

    let stage = el()
        .key("lightbox-stage")
        .absolute(size::ZERO, size::ZERO)
        .w_full()
        .h_full()
        .clip_soft(size::ZERO)
        .cursor(Cursor::Default)
        .on_background_press(WindowShell::close_image)
        .child(picture);

    let dims = layout.is_fit.then(|| {
        let mut pill = row()
            .key("lightbox-dims")
            .pin(Some(LIGHTBOX_INSET), Some(LIGHTBOX_INSET), None, None)
            .center_y()
            .gap(t.space.xs)
            .px(t.space.sm)
            .py(t.space.xs)
            .radius(radii::PILL)
            .fill(t.p.raised)
            .border(size::BORDER, t.p.border)
            .child(text(format!("{} × {}", px[0], px[1])).font(t.font.t.tabular).color(t.p.muted));
        if let Some((word, tip)) = source_note(source) {
            pill = pill
                .help(tip)
                .child(text("·").font(t.font.t.tabular).color(t.p.dim))
                .child(glyph(&ARCHIVE, ARCHIVE_BADGE_ICON).color(t.p.muted))
                .child(text(word).key("lightbox-source").font(t.font.t.chip).color(t.p.muted));
        }
        pill
    });

    let close = button(row().key("lightbox-close").label("Close image").size(LIGHTBOX_CLOSE, LIGHTBOX_CLOSE).center().radius(radii::PILL))
        .pin(None, Some(LIGHTBOX_INSET), Some(LIGHTBOX_INSET), None)
        .fill(t.p.raised)
        .border(size::BORDER, t.p.border)
        .hover_fill(t.p.hover)
        .shadow(size::SHADOW_Y, size::SHADOW_BLUR, t.p.shadow)
        .on_press(WindowShell::close_image)
        .child(glyph(&CLOSE, LIGHTBOX_CLOSE_ICON).color(t.p.text));

    let controls = row().pin(Some(size::ZERO), None, Some(size::ZERO), Some(LIGHTBOX_INSET)).center().child(zoom_pill(&layout, t));

    Some(
        el().key("lightbox-scrim")
            .role("dialog")
            .label("Image preview")
            .absolute(size::ZERO, size::ZERO)
            .w_full()
            .h_full()
            .fill(t.p.scrim_dark)
            .focusable(true)
            .no_focus_ring()
            .modal_tx(false, |s: &mut WindowShell, _tx: &mut Tx| s.close_image())
            .on_key_preview(WindowShell::preview)
            .on_layout_tx(|s: &mut WindowShell, [_, _, w, h], tx: &mut Tx| s.lightbox_at(w, h, tx))
            .on_magnify(|w: &mut WindowShell, ev, tx: &mut rune::Tx| w.lightbox_magnify(ev, tx))
            .on_smart_magnify(|w: &mut WindowShell, x, y, tx: &mut rune::Tx| w.lightbox_smart_magnify(x, y, tx))
            .on_wheel(|w: &mut WindowShell, ev, tx: &mut rune::Tx| w.lightbox_wheel(ev, tx))
            .child(stage)
            .children(dims)
            .child(close)
            .child(controls),
    )
}

fn zoom_pill(layout: &LightboxLayout, t: &Theme) -> El {
    let pct = button(
        row().key("lightbox-zoom-pct").label("Reset zoom to fit").w(LIGHTBOX_PILL_PCT_W).h(LIGHTBOX_PILL_BTN).center().radius(radii::PILL),
    )
    .hover_fill(t.p.hover)
    .on_press(WindowShell::lightbox_fit)
    .child(text(format!("{}%", layout.percent())).font(t.font.t.tabular).color(t.p.text));

    let divider = el().w(size::BORDER).h(LIGHTBOX_PILL_DIV_H).mx(t.space.xxs).fill(t.p.border);

    row()
        .key("lightbox-controls")
        .h(LIGHTBOX_PILL_H)
        .px(t.space.xs)
        .gap(t.space.xxs)
        .center_y()
        .radius(radii::PILL)
        .fill(t.p.raised)
        .border(size::BORDER, t.p.border)
        .shadow(size::SHADOW_Y, size::SHADOW_BLUR, t.p.shadow)
        .cursor(Cursor::Default)
        .on_background_press(WindowShell::keep_lightbox)
        .child(step_btn("lightbox-zoom-out", "Zoom out", &MINUS, layout.can_zoom_out, false, t))
        .child(pct)
        .child(step_btn("lightbox-zoom-in", "Zoom in", &PLUS, layout.can_zoom_in, true, t))
        .child(divider)
        .child(preset_btn("lightbox-fit", "Fit", "Fit to window", layout.is_fit, WindowShell::lightbox_fit, t))
        .child(preset_btn("lightbox-actual", "1:1", "Actual size", layout.is_actual, WindowShell::lightbox_actual, t))
}

fn step_btn(key: &str, label: &str, icon: &'static Icon, enabled: bool, zoom_in: bool, t: &Theme) -> El {
    let mut b = button(row().key(key).label(label).size(LIGHTBOX_PILL_BTN, LIGHTBOX_PILL_BTN).center().radius(radii::PILL))
        .disabled(!enabled)
        .opacity(if enabled { opacity::SHOWN } else { opacity::DISABLED })
        .on_press(move |s: &mut WindowShell| s.lightbox_step(zoom_in))
        .child(glyph(icon, LIGHTBOX_PILL_ICON).color(t.p.text));
    if enabled {
        b = b.hover_fill(t.p.hover);
    }
    b
}

fn preset_btn(key: &str, text_: &str, label: &str, active: bool, on_press: fn(&mut WindowShell), t: &Theme) -> El {
    let (font, color) = if active { (t.font.control_strong, t.p.accent) } else { (t.font.control, t.p.muted) };
    let mut b = button(row().key(key).label(label).px(t.space.sm).h(LIGHTBOX_PILL_BTN).center().radius(radii::PILL))
        .on_press(on_press)
        .child(text(text_.to_owned()).font(font).color(color));
    if active {
        b = b.fill(t.p.selection);
    } else {
        b = b.hover_fill(t.p.hover);
    }
    b
}
