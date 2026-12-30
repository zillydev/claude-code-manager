//! The delete confirm: a scrim and a card naming the sessions, each with the workers attached under it, and where each goes (Claude Code's to the app's trash under
//! `~/.claude` on its machine, Codex's to Codex's archive, OpenCode's archived in place, Antigravity's for good, which an
//! Agy-only delete's button says too), with Cancel and Delete; a machine that does not answer keeps its sessions, which it says. Escape, Cancel and a press outside dismiss it.

use crate::WindowShell;
use std::collections::BTreeSet;

use ccm_domain::{MachineId, Provider, SessionId};
use rune::{El, col, el, row, text};

use super::super::parts::{dialog, filled_button, mono_provider, name_text, scrim, text_button};
use crate::state::State;
use crate::state::deletes::DeleteAsk;
use crate::state::workers::workers;
use crate::tokens::{CONFIRM_NAMED, Theme, Tone, ems, opacity, size};

pub(in crate::views) fn confirm(s: &State, ask: &DeleteAsk, t: &Theme) -> El {
    let sessions = &s.deleting(ask);
    let one = sessions.len() == 1;
    let title = title(s, sessions);
    let providers = s.providers_of(sessions);
    let data = s.data();
    let machines: BTreeSet<MachineId> = sessions.iter().map(|id| data.machine_of(id)).collect();
    let trash = match machines.iter().collect::<Vec<_>>().as_slice() {
        [MachineId::Local] | [] => Trash::Mac,
        [one] => Trash::On(data.label_of(one)),
        _ => Trash::Their,
    };
    let consequences = providers.iter().map(|p| consequence(*p, one, &trash));
    let (reachable, unreached): (Vec<SessionId>, Vec<SessionId>) =
        sessions.iter().cloned().partition(|id| data.connected(&data.machine_of(id)));
    let offline: BTreeSet<String> = unreached.iter().map(|id| data.label_of(&data.machine_of(id))).collect();
    let refused = (!offline.is_empty()).then(|| {
        let says = match offline.into_iter().collect::<Vec<_>>().as_slice() {
            [one] => format!("{one} is offline: its sessions stay until it reconnects."),
            many => format!("{} are offline: their sessions stay until they reconnect.", many.join(" and ")),
        };
        text(says).key("delete-offline").wrap().w_full().font(t.font.control).color(t.p.muted)
    });
    let named = sessions.iter().take(CONFIRM_NAMED).map(|id| named_row(s, id, t));
    let more = sessions.len().saturating_sub(CONFIRM_NAMED);
    let mut list = col().key("delete-sessions").w_full().gap(t.space.xs).children(named);
    if more > 0 {
        list = list.child(text(format!("and {more} more")).key("delete-more").font(t.font.control).color(t.p.muted));
    }
    let cancel = text_button("delete-cancel", "Cancel", t).on_press(|w: &mut WindowShell| w.session_mut().cancel_delete());
    let verb = if providers == [Provider::Agy] { "Delete permanently" } else { "Delete" };
    let delete = filled_button("delete-confirm", verb, Tone::Danger, t);
    let delete = if reachable.is_empty() {
        delete.disabled(true).opacity(opacity::DISABLED)
    } else {
        delete.on_press(move |s: &mut WindowShell| s.session_mut().confirm_delete(reachable.clone()))
    };
    let actions = row().w_full().gap(t.space.sm).child(el().grow(size::FILL)).child(cancel).child(delete);
    let card =
        dialog("delete-dialog", "alertdialog", title.clone(), t.em(ems::DIALOG), |w: &mut WindowShell| w.session_mut().cancel_delete(), t)
            .child(text(title).key("delete-title").font(t.font.dialog_title).color(t.p.text))
            .child(list)
            .children(consequences.map(|(key, says)| text(says).key(key).wrap().w_full().font(t.font.control).color(t.p.warning)))
            .children(refused)
            .child(actions);
    scrim("delete-scrim", card, t)
}

/// "Delete 1 session and 27 workers?", naming only the kinds there are.
fn title(s: &State, sessions: &[SessionId]) -> String {
    let spawned = sessions.iter().filter(|id| s.workers.graph().is_attached(id)).count();
    let own = match sessions.len() - spawned {
        1 => "1 session".to_owned(),
        n => format!("{n} sessions"),
    };
    match (sessions.len() - spawned, spawned) {
        (_, 0) => format!("Delete {own}?"),
        (0, n) => format!("Delete {}?", workers(n)),
        (_, n) => format!("Delete {own} and {}?", workers(n)),
    }
}

/// Which machine's `~/.claude` trash Claude Code's files move to.
enum Trash {
    Mac,
    On(String),
    Their,
}

/// Where `provider`'s sessions go, as the confirm says it: its key and line. A remote's trash is on that machine, where
/// no macOS Trash is.
fn consequence(provider: Provider, one: bool, trash: &Trash) -> (&'static str, String) {
    const TRASH: &str = "~/.claude/.trash/claude-code-manager/";
    let whose = if one { "Its file moves" } else { "Claude Code sessions' files move" };
    let (key, says): (&'static str, &str) = match (provider, one) {
        (Provider::Claude, _) => {
            let where_ = match trash {
                Trash::Mac => ", not the macOS Trash.".to_owned(),
                Trash::On(machine) => format!(" on {machine}."),
                Trash::Their => " on each session's machine.".to_owned(),
            };
            return ("delete-trash", format!("{whose} to {TRASH}{where_}"));
        }
        (Provider::Agy, true) => {
            ("delete-permanent", "Antigravity keeps no trash: this session is deleted permanently and cannot be restored.")
        }
        (Provider::Agy, false) => ("delete-permanent", "Antigravity sessions are deleted permanently and cannot be restored."),
        (Provider::Codex, _) => ("delete-archive", "Codex sessions move to Codex's archive, where you can restore them."),
        (Provider::OpenCode, _) => (
            "delete-archive-opencode",
            "OpenCode sessions are archived, not erased. OpenCode stops listing them; search it for a session's id to open one.",
        ),
    };
    (key, says.to_owned())
}

fn named_row(s: &State, id: &SessionId, t: &Theme) -> El {
    let mut line = row().key(format!("deleting:{id}")).w_full().gap(t.space.xs + t.space.xxs).center_y();
    if let Some(r) = s.data().row(id) {
        line = line.child(mono_provider(r.provider, Tone::Muted, t));
    }
    line.child(name_text(s.data().name_of(id), "name", t.font.control).color(t.p.text))
}
