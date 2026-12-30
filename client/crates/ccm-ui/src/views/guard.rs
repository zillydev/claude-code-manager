//! The destructive action is separate from the focused, non-destructive quit action.
use super::parts::{button, dialog, dot, filled_button, glyph, mono_provider, name_text, padded_scrolling, scrim, text_button};
use crate::WindowShell;
use crate::state::{Closing, Guard, state_status};
use crate::tokens::{Theme, Tone, ems, radii, size};
use ccm_domain::{SessionId, SessionState};
use rune::{El, col, el, row, text};

pub(super) fn dialog_for(s: &crate::state::Data, g: &Guard, t: &Theme) -> El {
    let sessions = g
        .reason
        .running
        .iter()
        .map(|id| (id, SessionState::Running))
        .chain(g.reason.awaiting_input.iter().map(|id| (id, SessionState::AwaitingInput)));
    let cancel = text_button("guard-cancel", "Cancel", t);
    if let Closing::App(remotes) = &g.closing {
        let cancel = cancel.on_press(crate::WindowShell::cancel_guard);
        let mut list = col()
            .key("guard-sessions")
            .w_full()
            .px(t.space.md)
            .py(t.space.xs)
            .radius(radii::MEDIUM)
            .fill(t.p.bg)
            .border(size::BORDER, t.p.border);
        for (n, (id, state)) in sessions.enumerate() {
            if n > 0 {
                list = list.child(el().w_full().h(size::BORDER).fill(t.p.border));
            }
            let mut line = row()
                .key(format!("blocked:{id}"))
                .center_y()
                .w_full()
                .gap(t.space.sm)
                .py(t.space.sm)
                .child(dot(state_status(state), t.space.sm, t))
                .child(name_text(s.name_of(id), "name", t.font.item).grow(size::FILL).color(t.p.text));
            if let Some(r) = s.row(id) {
                line = line.child(
                    row().max_w(size::PROJECT_MAX_W).child(
                        text(crate::list::registry::row_label(&s.projects, s.place_of(r), r, None).text())
                            .key("project")
                            .truncate()
                            .font(t.font.control)
                            .color(t.p.dim),
                    ),
                );
            }
            list = list.child(line);
        }
        let local = remotes.is_empty();
        let stop = if local { "Stop & quit" } else { "Stop local & quit" };
        let stop = button(
            row().key("guard-stop").label(stop).px(t.space.lg).py(t.space.sm).radius(radii::MEDIUM).border(size::BORDER, t.p.danger),
        )
        .hover_fill(t.p.hover)
        .on_press(crate::WindowShell::stop_and_quit)
        .child(text(stop).font(t.font.control_strong).color(t.p.danger));
        let keep = filled_button("guard-confirm", "Quit & keep running", Tone::Accent, t)
            .py(t.space.sm)
            .radius(radii::MEDIUM)
            .gap(t.space.xs)
            .center_y()
            .child(glyph(&crate::tokens::glyphs::chat::CORNER_DOWN_LEFT, crate::tokens::chat::KEY_ICON).color(t.p.on_accent))
            .border(size::BORDER, t.p.accent)
            .autofocus()
            .on_press(crate::WindowShell::confirm_guard);
        let cancel = cancel.py(t.space.sm).border(size::ZERO, t.p.border);
        let actions =
            row().w_full().center_y().gap(t.space.sm).pt(t.space.sm).child(stop).child(el().grow(size::FILL)).child(cancel).child(keep);
        let mut summary = g.reason.summary();
        let copy = if local {
            "They keep running in the background after you quit."
        } else {
            summary.push_str(" on this Mac");
            "They keep running on this Mac after you quit."
        };
        let mut note = col().gap(t.space.xs).child(text(copy).key("guard-consequence").wrap().font(t.font.control).color(t.p.muted));
        if let Some((last, others)) = remotes.split_last() {
            let names = if others.is_empty() { last.clone() } else { format!("{} and {last}", others.join(", ")) };
            note = note.child(
                text(format!("Sessions on {names} aren’t affected.")).key("guard-remotes").wrap().font(t.font.control).color(t.p.dim),
            );
        }
        if g.stop_failed {
            note = note.child(
                text("Couldn’t confirm that all listed sessions stopped.").key("guard-error").wrap().font(t.font.control).color(t.p.danger),
            );
        }
        let title = "Quit Claude Code Manager?";
        let card = dialog("guard", "alertdialog", title, t.em(ems::SETTINGS), crate::WindowShell::cancel_guard, t)
            .shrink()
            .min_h(size::ZERO)
            .py(t.space.xl)
            .child(
                col()
                    .gap(t.space.sm)
                    .child(text(title).key("guard-title").font(t.font.name).color(t.p.text))
                    .child(text(summary).key("guard-summary").wrap().font(t.font.control).color(t.p.muted)),
            )
            .child(padded_scrolling(col().key("guard-scroll").w_full().shrink().min_h(size::ZERO).child(list), t))
            .child(note)
            .child(actions);
        return scrim("guard-scrim", card, t).padding(t.space.lg);
    }
    let cancel = cancel.on_press(|w: &mut WindowShell| w.session_mut().cancel_guard());
    let title = "End this session's CLI?";
    let blocked = sessions.map(|(id, state)| blocked_row(s, id, state, t));
    let anyway = filled_button("guard-confirm", "Close anyway", Tone::Danger, t)
        .on_press(|w: &mut WindowShell, tx: &mut rune::Tx| w.session_mut().confirm_guard(tx));
    let actions = row().w_full().gap(t.space.sm).child(el().grow(size::FILL)).child(cancel.autofocus()).child(anyway);
    let card = dialog("guard", "alertdialog", title, t.em(ems::DIALOG), |w: &mut WindowShell| w.session_mut().cancel_guard(), t)
        .child(text(title).key("guard-title").font(t.font.dialog_title).color(t.p.text))
        .child(text(g.reason.summary()).key("guard-summary").wrap().font(t.font.control).color(t.p.warning))
        .child(col().key("guard-sessions").w_full().gap(t.space.xs).children(blocked))
        .child(
            text("Ending it stops its turn and any background work.").key("guard-consequence").wrap().font(t.font.control).color(t.p.muted),
        )
        .child(actions);
    scrim("guard-scrim", card, t)
}
fn blocked_row(s: &crate::state::Data, id: &SessionId, state: SessionState, t: &Theme) -> El {
    let status = state_status(state);
    let line = row().key(format!("blocked:{id}")).w_full().gap(t.space.xs + t.space.xxs).center_y().child(dot(status, size::ROW_DOT, t));
    let line = match s.row(id) {
        Some(r) => line.child(mono_provider(r.provider, Tone::Muted, t)),
        None => line,
    };
    line.child(name_text(s.name_of(id), "name", t.font.control).color(t.p.text))
        .child(text(status.label()).key("doing").font(t.font.control).color(t.p.muted))
}
