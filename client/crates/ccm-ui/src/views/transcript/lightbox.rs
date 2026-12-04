//! A transcript image over the whole window (`InlineImage.tsx`'s lightbox): the window dimmed dark, the image centred
//! at its own size up to nine tenths of the window each way, rounded and shadowed. A press on the dark around it or
//! Escape closes it.

use rune::{El, SurfaceFit, Tx, col, el};

use crate::state::State;
use crate::tokens::transcript::{LIGHTBOX_MAX, LIGHTBOX_SHADOW, natural, ratio};
use crate::tokens::{Theme, radii, size};

/// The lightbox showing image `id`, or nothing when the transcript no longer holds it.
pub fn lightbox(s: &State, id: u64, t: &Theme) -> Option<El> {
    let image = s.transcript_view().images.get(id)?;
    let px = image.size()?;
    let (w, h) = natural(px);
    let picture = el()
        .key("lightbox-image")
        .role("image")
        .label("Image")
        .aspect_fit(ratio(px))
        .max_w(w)
        .max_h(h)
        .radius(radii::CONTROL)
        .shadow(LIGHTBOX_SHADOW.0, LIGHTBOX_SHADOW.1, t.p.shadow_deep)
        .pixels_fit(image.pixels(), SurfaceFit::Fit)
        .focusable(true)
        .no_focus_ring()
        .modal_tx(true, |s: &mut State, _tx: &mut Tx| s.close_image());
    let room = col().key("lightbox").w_frac(LIGHTBOX_MAX).h_frac(LIGHTBOX_MAX).center().child(picture);
    Some(col().key("lightbox-scrim").absolute(size::ZERO, size::ZERO).w_full().h_full().center().fill(t.p.scrim_dark).child(room))
}
