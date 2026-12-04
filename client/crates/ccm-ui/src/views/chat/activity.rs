//! The activity row over the box (`ActivityRow.tsx`): its mark, what the turn is doing in the text colour (dim once it
//! ended), its figures after ` · `, and the turn's clock at the right. The row keeps its height empty or not, so the box
//! never jumps; a 1 Hz wake (`State::flush_chat`) moves its clocks.

use ccm_domain::backend::chat::TurnOutcome;
use rune::{El, el, row, text};

use crate::chat::activity::{Icon, RowLine};
use crate::state::State;
use crate::tokens::chat::{ACTIVITY_H, ACTIVITY_ICON, spin};
use crate::tokens::glyphs::chat::SPINNER;
use crate::tokens::{Theme, radii, size};
use crate::views::parts::glyph;

pub(super) fn activity(s: &State, narrow: bool, t: &Theme) -> El {
    let slot = row().key("activity").w_full().h(ACTIVITY_H).px(t.space.xs).gap(t.space.sm).center_y();
    let Some(line) = s.chat_row_line() else { return slot };
    let p = t.p;
    let figure = |key: &str, says: &str| text(format!(" · {says}")).key(key).font(t.font.t.meta).color(p.muted);
    // Keyed by whether the turn ended, so a script can wait for the end.
    let key = if line.ended.is_some() { "activity-ended" } else { "activity-line" };
    let mut words = row().key(key).shrink().min_w(size::ZERO).center_y().help(line.tooltip()).children(phrase(&line, t));
    let wide = |f: &Option<String>| if narrow { None } else { f.clone() };
    words = words.children(wide(&line.tokens).map(|f| figure("activity-tokens", &f)));
    words = words.children(wide(&line.cause).map(|f| figure("activity-cause", &f)));
    words = words.children(line.step_time.as_ref().map(|f| figure("activity-step", f).font(t.font.t.tabular)));
    words = words.children(line.background.as_ref().map(|f| figure("activity-background", f).shrink().truncate()));
    words = words.children(s.chat_steered().map(|f| figure("activity-steered", &f).shrink().truncate()));
    // Keyed so a script can wait until a reply streams, or until a Stop cut it.
    words = words.children(line.writing.then(|| marker("activity-writing")));
    words = words.children((line.ended == Some(TurnOutcome::Stopped)).then(|| marker("activity-stopped")));
    let clock = line.turn_time.map(|f| text(f).key("activity-turn").font(t.font.t.tabular).color(p.muted));
    slot.child(mark(line.icon, t)).child(words).child(el().grow(size::FILL).min_w(size::ZERO)).children(clock)
}

/// A zero-size element that only carries `key`, for a script to wait on a state.
pub(super) fn marker(key: &str) -> El {
    el().key(key).size(size::ZERO, size::ZERO)
}

/// The phrase (dim once the turn ended), a retry's countdown in tabular figures where it sits in the words.
fn phrase(line: &RowLine, t: &Theme) -> Vec<El> {
    let ink = if line.ended.is_some() { t.p.muted } else { t.p.text };
    let says = |s: &str, key: &str| text(s.to_owned()).key(key).font(t.font.t.meta).color(ink);
    let split = line.countdown.as_deref().and_then(|c| Some((line.phrase.find(c)?, c)));
    let Some((at, countdown)) = split else { return vec![says(&line.phrase, "activity-phrase").shrink().truncate()] };
    let (head, tail) = (&line.phrase[..at], &line.phrase[at + countdown.len()..]);
    vec![
        says(head, "activity-phrase"),
        says(countdown, "activity-countdown").font(t.font.t.tabular),
        says(tail, "activity-tail").shrink().truncate(),
    ]
}

/// The row's mark in its 14-point box: the turning ring, the amber dot of a wait, ✓, or nothing.
fn mark(icon: Icon, t: &Theme) -> El {
    let slot = row().key("activity-mark").size(ACTIVITY_ICON, ACTIVITY_ICON).center();
    match icon {
        Icon::Spinner => slot.child(glyph(&SPINNER, ACTIVITY_ICON).color(t.p.muted).sequence(spin())),
        Icon::Still => slot.child(el().size(size::ROW_DOT, size::ROW_DOT).radius(radii::PILL).fill(t.p.warning)),
        Icon::Done => slot.child(text("✓").font(t.font.t.meta).color(t.p.muted)),
        Icon::None => slot,
    }
}
