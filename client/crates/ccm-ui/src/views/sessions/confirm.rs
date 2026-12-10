//! The delete confirm: a scrim and a card naming the sessions and where each goes (Claude Code's to the Trash,
//! Antigravity's for good, which an Agy-only delete's button says too), with Cancel and Delete. Codex sessions are left
//! out, and the card says so; with nothing else picked it only says so. Escape, Cancel and a press outside dismiss it.

use ccm_domain::{CODEX_NO_DELETE, SessionId};
use rune::{El, col, el, row, text};

use super::super::parts::{dialog, filled_button, mono_provider, name_text, scrim, text_button};
use crate::state::State;
use crate::tokens::{CONFIRM_NAMED, Theme, Tone, ems, size};

pub(in crate::views) fn confirm(s: &State, picked: &[SessionId], t: &Theme) -> El {
    let (sessions, kept) = s.deletable(picked);
    let sessions = sessions.as_slice();
    let one = sessions.len() == 1;
    let title = match sessions.len() {
        0 => "Nothing to delete".to_owned(),
        1 => "Delete 1 session?".to_owned(),
        n => format!("Delete {n} sessions?"),
    };
    let (claude, agy) = s.providers_of(sessions);
    let mut consequences = Vec::new();
    if claude {
        let says = if one {
            "It moves to the Trash, where you can restore it."
        } else {
            "Claude Code sessions move to the Trash, where you can restore them."
        };
        consequences.push(("delete-trash", says));
    }
    if agy {
        let says = if one {
            "Antigravity keeps no trash: this session is deleted permanently and cannot be restored."
        } else {
            "Antigravity sessions are deleted permanently and cannot be restored."
        };
        consequences.push(("delete-permanent", says));
    }
    let left_out = format!("{CODEX_NO_DELETE}: {kept} left out.");
    if kept > 0 {
        consequences.push(("delete-codex", left_out.as_str()));
    }
    let named = sessions.iter().take(CONFIRM_NAMED).map(|id| named_row(s, id, t));
    let more = sessions.len().saturating_sub(CONFIRM_NAMED);
    let mut list = col().key("delete-sessions").w_full().gap(t.space.xs).children(named);
    if more > 0 {
        list = list.child(text(format!("and {more} more")).key("delete-more").font(t.font.control).color(t.p.muted));
    }
    let cancel = text_button("delete-cancel", if sessions.is_empty() { "Close" } else { "Cancel" }, t).on_press(State::cancel_delete);
    let ids = sessions.to_vec();
    let verb = if agy && !claude { "Delete permanently" } else { "Delete" };
    let delete = (!ids.is_empty())
        .then(|| filled_button("delete-confirm", verb, Tone::Danger, t).on_press(move |s: &mut State| s.confirm_delete(ids.clone())));
    let actions = row().w_full().gap(t.space.sm).child(el().grow(size::FILL)).child(cancel).children(delete);
    let card = dialog("delete-dialog", "alertdialog", title.clone(), t.em(ems::DIALOG), State::cancel_delete, t)
        .child(text(title).key("delete-title").font(t.font.dialog_title).color(t.p.text))
        .child(list)
        .children(consequences.into_iter().map(|(key, says)| text(says).key(key).wrap().w_full().font(t.font.control).color(t.p.warning)))
        .child(actions);
    scrim("delete-scrim", card, t)
}

fn named_row(s: &State, id: &SessionId, t: &Theme) -> El {
    let mut line = row().key(format!("deleting:{id}")).w_full().gap(t.space.xs + t.space.xxs).center_y();
    if let Some(r) = s.data().row(id) {
        line = line.child(mono_provider(r.provider, Tone::Muted, t));
    }
    line.child(name_text(s.data().name_of(id), "name", t.font.control).color(t.p.text))
}
