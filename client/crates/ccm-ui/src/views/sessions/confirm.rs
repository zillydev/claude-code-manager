//! The delete confirm: a scrim and a card naming the sessions and where each goes (Claude Code's to the app's trash under
//! `~/.claude`, Codex's to Codex's archive, Antigravity's for good, which an Agy-only delete's button says too), with
//! Cancel and Delete. Escape, Cancel and a press outside dismiss it.

use ccm_domain::{Provider, SessionId};
use rune::{El, col, el, row, text};

use super::super::parts::{dialog, filled_button, mono_provider, name_text, scrim, text_button};
use crate::state::State;
use crate::tokens::{CONFIRM_NAMED, Theme, Tone, ems, size};

pub(in crate::views) fn confirm(s: &State, sessions: &[SessionId], t: &Theme) -> El {
    let one = sessions.len() == 1;
    let title = if one { "Delete 1 session?".to_owned() } else { format!("Delete {} sessions?", sessions.len()) };
    let providers = s.providers_of(sessions);
    let consequences = providers.iter().map(|p| consequence(*p, one));
    let named = sessions.iter().take(CONFIRM_NAMED).map(|id| named_row(s, id, t));
    let more = sessions.len().saturating_sub(CONFIRM_NAMED);
    let mut list = col().key("delete-sessions").w_full().gap(t.space.xs).children(named);
    if more > 0 {
        list = list.child(text(format!("and {more} more")).key("delete-more").font(t.font.control).color(t.p.muted));
    }
    let cancel = text_button("delete-cancel", "Cancel", t).on_press(State::cancel_delete);
    let ids = sessions.to_vec();
    let verb = if providers == [Provider::Agy] { "Delete permanently" } else { "Delete" };
    let delete = filled_button("delete-confirm", verb, Tone::Danger, t).on_press(move |s: &mut State| s.confirm_delete(ids.clone()));
    let actions = row().w_full().gap(t.space.sm).child(el().grow(size::FILL)).child(cancel).child(delete);
    let card = dialog("delete-dialog", "alertdialog", title.clone(), t.em(ems::DIALOG), State::cancel_delete, t)
        .child(text(title).key("delete-title").font(t.font.dialog_title).color(t.p.text))
        .child(list)
        .children(consequences.map(|(key, says)| text(says).key(key).wrap().w_full().font(t.font.control).color(t.p.warning)))
        .child(actions);
    scrim("delete-scrim", card, t)
}

/// Where `provider`'s sessions go, as the confirm says it: its key and line.
fn consequence(provider: Provider, one: bool) -> (&'static str, &'static str) {
    match (provider, one) {
        (Provider::Claude, true) => ("delete-trash", "Its file moves to ~/.claude/.trash/claude-code-manager/, not the macOS Trash."),
        (Provider::Claude, false) => {
            ("delete-trash", "Claude Code sessions' files move to ~/.claude/.trash/claude-code-manager/, not the macOS Trash.")
        }
        (Provider::Agy, true) => {
            ("delete-permanent", "Antigravity keeps no trash: this session is deleted permanently and cannot be restored.")
        }
        (Provider::Agy, false) => ("delete-permanent", "Antigravity sessions are deleted permanently and cannot be restored."),
        (Provider::Codex, _) => ("delete-archive", "Codex sessions move to Codex's archive, where you can restore them."),
    }
}

fn named_row(s: &State, id: &SessionId, t: &Theme) -> El {
    let mut line = row().key(format!("deleting:{id}")).w_full().gap(t.space.xs + t.space.xxs).center_y();
    if let Some(r) = s.data().row(id) {
        line = line.child(mono_provider(r.provider, Tone::Muted, t));
    }
    line.child(name_text(s.data().name_of(id), "name", t.font.control).color(t.p.text))
}
