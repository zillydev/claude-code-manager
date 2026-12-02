//! The selected session's summary through rune-kit's `Markdown`, and how the list changed at its last
//! load through rune-kit's `DiffView`.

use rune::{El, col, text};
use rune_kit::Markdown;
use rune_kit::diff::DiffView;

use crate::state::State;
use crate::tokens::{Palette, font, kit, radii, size, spacing};

pub(super) fn pane(s: &State, dark: bool, p: Palette) -> El {
    let k = kit(dark);
    let summary = match s.selected() {
        Some(r) => format!("### {}\n\n`{}` · **{}**\n\nSession `{}`", r.title, r.project, r.state.label(), r.id),
        None => "Select a session to see its summary.".to_owned(),
    };
    col()
        .key("detail")
        .grow(size::FILL)
        .min_w(size::ZERO)
        .h_full()
        .gap(spacing::MD)
        .padding(spacing::MD)
        .radius(radii::CARD)
        .fill(p.card)
        .border(size::BORDER, p.border)
        .child(col().key("detail-md").w_full().child(Markdown::new(summary).build(&k)))
        .child(text("Changes at last load").key("changes-title").font(font::LABEL).color(p.muted))
        .child(
            col()
                .key("changes")
                .w_full()
                .h(size::DIFF_H)
                .child(DiffView::new(State::changes, State::changes_mut).key("kit-diff").build(s, &k)),
        )
}
