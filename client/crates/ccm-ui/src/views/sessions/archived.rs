//! What the sessions list draws of its archived rows: the fold at its end that counts and shows them, and over the footer,
//! for a while, what the last archive came to with its Undo.

use crate::WindowShell;
use rune::{El, col, row, text};

use super::super::parts::{button, glyph, hairline, name_text, tool};
use crate::state::State;
use crate::state::archive::FOLD;
use crate::tokens::glyphs::{ARCHIVE, CHEVRON_RIGHT, CLOSE, FOLD_OPEN};
use crate::tokens::{Theme, Tone, radii, size};

/// "Archived (N)" under a chevron that points right while the rows are folded and down while they show.
pub(super) fn fold(s: &State, t: &Theme) -> El {
    let open = s.archive_open();
    let says = format!("Archived ({})", s.archived_len());
    let label = if open { format!("{says}: hide them") } else { format!("{says}: show them") };
    let chevron = glyph(if open { &FOLD_OPEN } else { &CHEVRON_RIGHT }, size::META_ICON).color(t.p.muted);
    let line = row().w_full().px(t.space.sm).py(t.space.sm).gap(t.space.xs).center_y();
    button(col().key(FOLD).label(label).w_full())
        .expanded(open)
        .hover_fill(t.p.hover)
        .on_press(|w: &mut WindowShell| w.session_mut().fold_archived())
        .child(line.child(chevron).child(text(says).key("archived-count").font(t.font.control).color(t.p.muted)))
        .child(hairline(t))
}

pub(super) fn strip(s: &State, t: &Theme) -> Option<El> {
    let note = s.archive_note()?;
    let undo = (!note.undo.is_empty()).then(|| {
        button(row().key("archive-undo").label("Undo the archive (⌘Z)").px(t.space.xs).radius(radii::CONTROL).hover_fill(t.p.hover))
            .preserve_focus_on_press(true)
            .on_press(|w: &mut WindowShell| w.session_mut().undo_archive())
            .child(text("Undo").font(t.font.control).color(t.p.accent))
    });
    let says = s.archive_says(note).map(|says| name_text(says, "archive-says", t.font.control).color(t.p.muted));
    let refusal = note
        .refusal()
        .map(|why| text(why).key("archive-refusal").w_full().wrap_anywhere().font(t.font.control).color(t.p.tone(Tone::Warning)));
    let words = col().grow(size::FILL).min_w(size::ZERO).gap(t.space.xxs);
    let words = words.children(says.map(|says| row().w_full().child(says))).children(refusal);
    let dismiss = tool("archive-dismiss", "Dismiss", &CLOSE, t).on_press(|w: &mut WindowShell| w.session_mut().dismiss_archive_note());
    let line = row()
        .key("archive-strip")
        .role("status")
        .w_full()
        .pl(t.space.sm)
        .pr(t.space.xs)
        .py(t.space.xs)
        .gap(t.space.sm)
        .center_y()
        .child(glyph(&ARCHIVE, size::META_ICON).color(t.p.muted))
        .child(words)
        .children(undo)
        .child(dismiss);
    Some(col().w_full().child(hairline(t)).child(line))
}
