//! The workers a session spawned: their count on its row and in the header, and the popover that button (or ⌘J) opens.

mod popover;

use crate::WindowShell;
use ccm_domain::SessionId;
use ccm_domain::workers::WorkerTally;
use rune::{El, Tx, row, text};

use super::parts::{button, glyph};
use crate::state::State;
use crate::tokens::glyphs::WORKERS;
use crate::tokens::{Theme, radii, size};

pub(super) use popover::popover;

/// The header's Workers button.
const HEADER_WORKERS: &str = "header-workers";

/// How many of a family do something.
pub(super) fn active(tally: &WorkerTally) -> usize {
    tally.running + tally.background + tally.waiting
}

/// `4/86` while workers do something, else `27`.
fn count(tally: &WorkerTally) -> String {
    match active(tally) {
        0 => tally.total.to_string(),
        n => format!("{n}/{}", tally.total),
    }
}

/// What a row's facts line says of its workers: as `count`, or who needs the user.
pub(super) fn row_count(tally: &WorkerTally) -> String {
    match tally.escalated {
        0 => count(tally),
        n => format!("{n} waiting"),
    }
}

/// The count on `id`'s row, whose press opens the session with its workers up; in a `tight` line it gives way.
pub(super) fn badge(id: &SessionId, tally: &WorkerTally, tight: bool, t: &Theme) -> El {
    let ink = t.p.worker_count(active(tally), tally.waiting);
    let label = format!("Workers: {} of {} active", active(tally), tally.total);
    let id = id.clone();
    let says = text(row_count(tally)).key("workers-count").font(t.font.caption).color(ink);
    let shape =
        row().key("workers").label(label).px(t.space.xs).gap(t.space.xs).center_y().radius(radii::CONTROL).border(size::BORDER, t.p.clear);
    let (shape, says) = if tight { (shape.shrink().min_w(size::ZERO), says.shrink().truncate()) } else { (shape, says) };
    // `bg` + `border` stand out on both an unselected row's `hover` fill and a selected row's `selection` tint.
    button(shape)
        .hover_fill(t.p.bg)
        .hover_border(t.p.border)
        .on_press(move |s: &mut WindowShell, tx: &mut Tx| s.session_mut().show_workers(&id, "", tx))
        .child(glyph(&WORKERS, size::META_ICON).color(ink))
        .child(says)
}

/// The header's button while the open session, or the owner of the open worker, has workers: tinted and in the accent
/// while the popover is up.
pub(super) fn header_button(s: &State, t: &Theme) -> Option<El> {
    let tally = s.workers.tally(&s.workers_owner()?)?;
    let open = s.workers_open();
    let (edge, ink) = if open { (t.p.accent, t.p.accent) } else { (t.p.border, t.p.worker_count(active(tally), tally.waiting)) };
    let help = "The workers this session spawned (⌘J)";
    let shape = row().key(HEADER_WORKERS).label(help).help(help).px(t.space.sm).py(t.space.xs).gap(t.space.xs).center_y();
    let b = button(shape.radius(radii::CONTROL).border(size::BORDER, edge))
        .checked(open)
        .hover_border(t.p.accent)
        .on_press(|s: &mut WindowShell, tx: &mut Tx| _ = s.session_mut().toggle_workers(tx))
        .child(glyph(&WORKERS, size::META_ICON).color(ink))
        .child(text(count(tally)).key("value").font(t.font.control).color(ink));
    Some(if open { b.fill(t.p.selection) } else { b })
}
