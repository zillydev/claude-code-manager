//! The session list: one row per session, keyed `session:<id>`, pressed to select it.

use ccm_domain::SessionRow;
use rune::{El, col, row, text};

use crate::state::State;
use crate::tokens::{Palette, Tone, font, radii, size, spacing};

pub(super) fn list(s: &State, p: Palette) -> El {
    let selected = s.selected().map(|r| &r.id);
    col()
        .key("session-rows")
        .w(size::LIST_W)
        .h_full()
        .gap(spacing::XS)
        .children(s.rows().iter().map(|r| session_row(r, selected == Some(&r.id), p)))
}

fn session_row(r: &SessionRow, selected: bool, p: Palette) -> El {
    let id = r.id.clone();
    let state = p.tone(if r.state.is_busy() { Tone::Busy } else { Tone::Muted });
    let mut el = col()
        .key(format!("session:{}", r.id))
        .label(r.title.clone())
        .w_full()
        .padding(spacing::SM)
        .gap(spacing::XS)
        .radius(radii::CONTROL)
        .child(text(r.title.clone()).key("title").truncate().font(font::BODY).color(p.text))
        .child(
            row()
                .gap(spacing::SM)
                .child(text(r.project.clone()).key("project").font(font::LABEL).color(p.muted))
                .child(text(r.state.label()).key("state").font(font::LABEL).color(state)),
        )
        .on_press(move |s: &mut State| s.select(&id));
    if selected {
        el = el.fill(p.selected);
    }
    el
}
