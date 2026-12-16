//! The activity row over the box (or, while the session's machine reconnects past a moment, a quiet line saying so):
//! its mark, what the turn is doing in the text colour (dim once it ended), its figures after ` · `, the turn's clock
//! at the right and, past it, the background tasks' chip, so ticking digits never move the chip under the pointer. The
//! row keeps its height empty or not, so the box never jumps; a 1 Hz wake (`State::flush_chat`) moves its clocks.

use ccm_domain::backend::chat::TurnOutcome;
use rune::{El, el, row, text};

use crate::chat::activity::{Icon, RowLine};
use crate::state::State;
use crate::state::catalog::Link;
use crate::tokens::chat::{ACTIVITY_H, ACTIVITY_ICON};
use crate::tokens::{Theme, radii, size};

pub(super) fn activity(s: &State, narrow: bool, t: &Theme) -> El {
    let slot = row().key("activity").w_full().h(ACTIVITY_H).px(t.space.xs).gap(t.space.sm).center_y();
    if s.active_link() == Link::Reconnecting
        && let Some(machine) = s.unreached_machine()
    {
        let says = text(format!("Reconnecting to {machine}…")).key("activity-reconnecting").shrink().truncate();
        return slot.child(says.font(t.font.t.meta).color(t.p.muted));
    }
    let chip = super::tasks::slot(s.task_chip(narrow).as_ref(), s.chat.tasks.is_some(), t);
    let Some(line) = s.chat_row_line() else { return slot.child(el().grow(size::FILL)).children(chip) };
    let p = t.p;
    let figure = |key: &str, says: &str| text(format!(" · {says}")).key(key).font(t.font.t.meta).color(p.muted);
    // Keyed by whether the turn ended, so a script can wait for the end.
    let key = if line.ended.is_some() { "activity-ended" } else { "activity-line" };
    let words = row().key(key).shrink().min_w(size::ZERO).center_y().children(phrase(&line, t));
    // A narrow pane drops the tokens and cause, so only then does the whole line add to what the row shows.
    let dropped = narrow && (line.tokens.is_some() || line.cause.is_some());
    let mut words = if dropped { words.help(line.tooltip()) } else { words };
    let wide = |f: &Option<String>| if narrow { None } else { f.clone() };
    words = words.children(wide(&line.tokens).map(|f| figure("activity-tokens", &f)));
    words = words.children(wide(&line.cause).map(|f| figure("activity-cause", &f)));
    words = words.children(line.step_time.as_ref().map(|f| figure("activity-step", f).font(t.font.t.tabular)));
    words = words
        .children(line.background.as_ref().map(|f| figure("activity-background", f).help_when_truncated(f.clone()).shrink().truncate()));
    words = words.children(s.chat_steered().map(|f| figure("activity-steered", &f).help_when_truncated(f.clone()).shrink().truncate()));
    // Keyed so a script can wait until a reply streams, or until a Stop cut it.
    words = words.children(line.writing.then(|| marker("activity-writing")));
    words = words.children((line.ended == Some(TurnOutcome::Stopped)).then(|| marker("activity-stopped")));
    let clock = line.turn_time.map(|f| text(f).key("activity-turn").font(t.font.t.tabular).color(p.muted));
    slot.child(mark(line.icon, t)).child(words).child(el().grow(size::FILL).min_w(size::ZERO)).children(clock).children(chip)
}

/// A zero-size element that only carries `key`, for a script to wait on a state.
pub(super) fn marker(key: &str) -> El {
    el().key(key).size(size::ZERO, size::ZERO)
}

/// The phrase (dim once the turn ended), a retry's countdown in tabular figures where it sits in the words; a cut phrase
/// shows its whole text as a tooltip.
fn phrase(line: &RowLine, t: &Theme) -> Vec<El> {
    let ink = if line.ended.is_some() { t.p.muted } else { t.p.text };
    let says = |s: &str, key: &str| text(s.to_owned()).key(key).font(t.font.t.meta).color(ink);
    let split = line.countdown.as_deref().and_then(|c| Some((line.phrase.find(c)?, c)));
    let cut = |el: El| el.help_when_truncated(line.phrase.clone()).shrink().truncate();
    let Some((at, countdown)) = split else { return vec![cut(says(&line.phrase, "activity-phrase"))] };
    let (head, tail) = (&line.phrase[..at], &line.phrase[at + countdown.len()..]);
    vec![says(head, "activity-phrase"), says(countdown, "activity-countdown").font(t.font.t.tabular), cut(says(tail, "activity-tail"))]
}

/// The row's mark in its 14-point box: the working tone's dot while the turn runs, the amber dot of a wait, ✓, or
/// nothing.
fn mark(icon: Icon, t: &Theme) -> El {
    let slot = row().key("activity-mark").size(ACTIVITY_ICON, ACTIVITY_ICON).center();
    let dot = el().size(size::ROW_DOT, size::ROW_DOT).radius(radii::PILL);
    match icon {
        Icon::Working => slot.child(dot.fill(t.p.working)),
        Icon::Still => slot.child(dot.fill(t.p.warning)),
        Icon::Done => slot.child(text("✓").font(t.font.t.meta).color(t.p.muted)),
        Icon::None => slot,
    }
}
