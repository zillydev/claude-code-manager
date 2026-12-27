//! The workers a session spawned: their count on its row and in the header, and the popover that button (or ⌘J) opens.

mod popover;

use ccm_domain::SessionId;
use ccm_domain::workers::WorkerTally;
use rune::{El, Span, Tx, rich, row};

use super::parts::{button, glyph};
use crate::state::State;
use crate::tokens::glyphs::WORKERS;
use crate::tokens::{Theme, radii, size};

pub(super) use popover::popover;

/// The header's Workers button.
const HEADER_WORKERS: &str = "header-workers";

/// How many of a family do something.
fn active(tally: &WorkerTally) -> usize {
    tally.running + tally.background + tally.waiting
}

/// `4/86` while workers do something, else `27`; and how much of it, from its start, says who is at work.
fn count(tally: &WorkerTally) -> (String, usize) {
    match active(tally) {
        0 => (tally.total.to_string(), 0),
        n => (format!("{n}/{}", tally.total), n.to_string().len()),
    }
}

/// What a row's facts line says of its workers: as `count`, or who needs the user.
pub(super) fn row_count(tally: &WorkerTally) -> (String, usize) {
    match tally.escalated {
        0 => count(tally),
        n => {
            let says = format!("{n} waiting");
            let len = says.len();
            (says, len)
        }
    }
}

/// The count on `id`'s row, whose press opens the session with its workers up; in a `tight` line it gives way.
pub(super) fn badge(id: &SessionId, tally: &WorkerTally, tight: bool, t: &Theme) -> El {
    let (says, lead) = row_count(tally);
    let ink = t.p.at_work(tally.waiting > 0);
    let mark = if lead > 0 { ink } else { t.p.muted };
    let label = format!("Workers: {} of {} active", active(tally), tally.total);
    let id = id.clone();
    let says = rich(says, vec![Span::new(0, lead).color(ink)]).key("workers-count").font(t.font.caption).color(t.p.muted);
    let shape =
        row().key("workers").label(label).px(t.space.xs).gap(t.space.xs).center_y().radius(radii::CONTROL).border(size::BORDER, t.p.clear);
    let (shape, says) = if tight { (shape.shrink().min_w(size::ZERO), says.shrink().truncate()) } else { (shape, says) };
    // `bg` + `border` stand out on both an unselected row's `hover` fill and a selected row's `selection` tint.
    button(shape)
        .hover_fill(t.p.bg)
        .hover_border(t.p.border)
        .on_press(move |s: &mut State, tx: &mut Tx| s.show_workers(&id, "", tx))
        .child(glyph(&WORKERS, size::META_ICON).color(mark))
        .child(says)
}

/// The header's button while the open session, or the owner of the open worker, has workers: tinted and in the accent
/// while the popover is up.
pub(super) fn header_button(s: &State, t: &Theme) -> Option<El> {
    let tally = s.workers.tally(&s.workers_owner()?)?;
    let (says, lead) = count(tally);
    let open = s.workers_open();
    let (edge, ink) = if open { (t.p.accent, t.p.accent) } else { (t.p.border, t.p.muted) };
    let help = "The workers this session spawned (⌘J)";
    let shape = row().key(HEADER_WORKERS).label(help).help(help).px(t.space.sm).py(t.space.xs).gap(t.space.xs).center_y();
    let b = button(shape.radius(radii::CONTROL).border(size::BORDER, edge))
        .checked(open)
        .hover_border(t.p.accent)
        .on_press(|s: &mut State, tx: &mut Tx| _ = s.toggle_workers(tx))
        .child(glyph(&WORKERS, size::META_ICON).color(ink))
        .child(rich(says, vec![Span::new(0, lead).color(t.p.at_work(tally.waiting > 0))]).key("value").font(t.font.control).color(ink));
    Some(if open { b.fill(t.p.selection) } else { b })
}
