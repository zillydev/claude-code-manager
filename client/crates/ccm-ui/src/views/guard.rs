//! The close guard's dialog: a scrim and a centred card naming each session that is running or waits for an answer,
//! by its CLI's mark and its name, with "Cancel" (focused as it opens) and "Close anyway" / "Quit anyway". Escape,
//! Cancel and a press outside dismiss it.

use ccm_domain::{SessionId, SessionState};
use rune::{El, col, el, row, text};

use super::parts::{dialog, dot, filled_button, mono_provider, name_text, scrim, text_button};
use crate::state::{Closing, Guard, State, state_status};
use crate::tokens::{Theme, Tone, ems, size};

pub(super) fn dialog_for(s: &State, g: &Guard, t: &Theme) -> El {
    let (title, consequence, confirm) = match &g.closing {
        Closing::Window => ("Close this window?", "Closing it ends the CLIs this window runs.", "Close anyway"),
        Closing::App => ("Quit Claude Code Manager?", "Quitting ends every CLI the app runs.", "Quit anyway"),
        Closing::Host(_) => ("End this session's CLI?", "Ending it stops its turn and any background work.", "Close anyway"),
    };
    let blocked = g
        .reason
        .running
        .iter()
        .map(|id| (id, SessionState::Running))
        .chain(g.reason.awaiting_input.iter().map(|id| (id, SessionState::AwaitingInput)))
        .map(|(id, state)| blocked_row(s, id, state, t));
    let cancel = text_button("guard-cancel", "Cancel", t).autofocus().on_press(State::cancel_guard);
    let anyway = filled_button("guard-confirm", confirm, Tone::Danger, t).on_press_tx(State::confirm_guard);
    let actions = row().w_full().gap(t.space.sm).child(el().grow(size::FILL)).child(cancel).child(anyway);
    let card = dialog("guard", "alertdialog", title, t.em(ems::DIALOG), State::cancel_guard, t)
        .child(text(title).key("guard-title").font(t.font.dialog_title).color(t.p.text))
        .child(text(g.reason.summary()).key("guard-summary").wrap().font(t.font.control).color(t.p.warning))
        .child(col().key("guard-sessions").w_full().gap(t.space.xs).children(blocked))
        .child(text(consequence).key("guard-consequence").wrap().font(t.font.control).color(t.p.muted))
        .child(actions);
    scrim("guard-scrim", card, t)
}

fn blocked_row(s: &State, id: &SessionId, state: SessionState, t: &Theme) -> El {
    let status = state_status(state);
    let line = row().key(format!("blocked:{id}")).w_full().gap(t.space.xs + t.space.xxs).center_y().child(dot(status, size::ROW_DOT, t));
    let line = match s.data().row(id) {
        Some(r) => line.child(mono_provider(r.provider, Tone::Muted, t)),
        None => line,
    };
    line.child(name_text(s.data().name_of(id), "name", t.font.control).color(t.p.text))
        .child(text(status.label()).key("doing").font(t.font.control).color(t.p.muted))
}
