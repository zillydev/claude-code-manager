//! The notices over the box (an archived session's, with Unarchive, then an offline machine's first, with Retry, then an archived workspace's, with Unarchive):
//! unboxed lines in their tone, wrapping, each followed by its buttons (the first action filled, the rest bordered); under a failure's words, what the CLI said, dim, its whole text on hover, the buttons
//! centred beside both. The line under a refused send or key sits here too.

use crate::WindowShell;
use rune::{El, Tx, col, row, text};

use crate::chat::notice::{Action, Notice};
use crate::state::State;
use crate::state::catalog::Link;
use crate::tokens::{Theme, Tone, radii, size};
use crate::views::parts::button;

/// The failure or exit notice, or a new workspace's banner, then the line, each only while there is one.
pub(super) fn notices(s: &State, t: &Theme) -> Option<El> {
    let offline = (s.active_link() == Link::Offline).then(|| s.unreached_machine()).flatten().map(|m| {
        let says = format!("{m} is offline. Your draft is kept, and its agents may still be running.");
        let retry =
            secondary("machine-retry", "Retry", Some("Reconnect now"), t).on_press(|w: &mut WindowShell| w.session_mut().retry_machine());
        notice_line("machine-offline", &says, Tone::Muted, None, t).children([retry])
    });
    let notice = offline.or_else(|| archived(s, t)).or_else(|| s.chat_notice().map(|n| failure(&n, t)));
    let line = s.chat.line.as_ref().map(|l| {
        let anyway = l
            .send_anyway
            .then(|| secondary("line-send-anyway", "Send anyway", None, t).on_press(|w: &mut WindowShell| w.session_mut().send_anyway()));
        let dismiss = secondary("line-dismiss", "Dismiss", None, t).on_press(|w: &mut WindowShell| w.session_mut().dismiss_line());
        notice_line("chat-line", &l.text, Tone::Warning, None, t).children(anyway).child(dismiss)
    });
    let lazy = super::lazy::banner(s, t);
    let away = session_archived(s, t);
    if notice.is_none() && line.is_none() && lazy.is_none() && away.is_none() {
        return None;
    }
    Some(col().key("chat-notices").w_full().gap(t.space.xs).children(away).children(notice).children(lazy).children(line))
}

/// An archived session reads and takes prompts as any does; the next one brings it back, or Unarchive now.
fn session_archived(s: &State, t: &Theme) -> Option<El> {
    let id = s.active().filter(|row| s.is_archived(row))?.id.clone();
    let back = secondary("session-unarchive", "Unarchive", None, t)
        .on_press(move |w: &mut WindowShell| w.session_mut().unarchive_sessions(std::slice::from_ref(&id)));
    Some(notice_line("session-archived", "Archived. Your next message brings it back.", Tone::Muted, None, t).child(back))
}

/// Why the box sends nothing in an archived workspace, and the way on: Unarchive, or how far it is.
fn archived(s: &State, t: &Theme) -> Option<El> {
    let id = s.archived_here()?.id.clone();
    let line = |says: &str| notice_line("workspace-archived", says, Tone::Warning, None, t);
    if let Some(moving) = s.moving(&id) {
        return Some(line(&moving));
    }
    let back =
        secondary("workspace-unarchive", "Unarchive", None, t).on_press(move |s: &mut WindowShell| s.session_mut().unarchive_project(&id));
    Some(line("This workspace is archived. Unarchive it to continue. Your draft is kept.").child(back))
}

fn failure(n: &Notice, t: &Theme) -> El {
    let buttons = n.actions.iter().map(|a| {
        let key = format!("notice-{}", a.label().to_lowercase().replace(' ', "-"));
        let b = if n.primary.as_ref() == Some(a) {
            primary(&key, a.label(), a.tooltip().as_deref(), t)
        } else {
            secondary(&key, a.label(), a.tooltip().as_deref(), t)
        };
        match a.clone() {
            Action::Retry => b.on_press(|w: &mut WindowShell| w.session_mut().retry()),
            Action::Edit => b.on_press(|w: &mut WindowShell| w.session_mut().edit_failed()),
            Action::Dismiss => b.on_press(|w: &mut WindowShell| w.session_mut().dismiss_notice()),
            Action::OpenUrl(url) => b.on_press(move |_: &mut WindowShell, tx: &mut Tx| drop(tx.open_url(&url))),
        }
    });
    let detail = n.detail.as_ref().map(|d| {
        let says = text(d.clone()).key("notice-detail").w_full().wrap_anywhere().selectable(true).selection_color(t.p.text_selection);
        let says = says.font(t.font.t.meta).color(t.p.muted);
        match &n.tooltip {
            Some(whole) => says.help(whole.clone()),
            None => says,
        }
    });
    notice_line("chat-notice", &n.text, n.tone, detail, t).children(buttons)
}

/// A notice's line: its words in `tone` over the `detail` line, wrapping, then whatever buttons the caller adds.
fn notice_line(key: &str, says: &str, tone: Tone, detail: Option<El>, t: &Theme) -> El {
    let says = text(says.to_owned()).key("text").w_full().wrap_anywhere().font(t.font.t.meta).color(t.p.tone(tone));
    let words = col().key("words").grow(size::FILL).min_w(size::ZERO).child(says).children(detail);
    row().key(key).role("status").w_full().flex_wrap().px(t.space.xs).gap(t.space.sm).center_y().child(words)
}

/// A notice's filled action (`Button kind="primary"`, `h-6 px-2`).
fn primary(key: &str, label: &str, tooltip: Option<&str>, t: &Theme) -> El {
    let b = button(row().key(key).label(label).h(size::TOOL).px(t.space.sm).center().radius(radii::CONTROL))
        .preserve_focus_on_press(true)
        .fill(t.p.accent_emphasis)
        .hover_fill(t.p.accent_emphasis_hover)
        .child(text(label.to_owned()).font(t.font.t.meta).color(t.p.on_accent));
    helped(b, tooltip)
}

/// A notice's bordered action (`Button kind="secondary"`): dim, its border and words lighting under the pointer.
fn secondary(key: &str, label: &str, tooltip: Option<&str>, t: &Theme) -> El {
    let b = button(row().key(key).label(label).h(size::TOOL).px(t.space.sm).center().radius(radii::CONTROL))
        .preserve_focus_on_press(true)
        .border(size::BORDER, t.p.border)
        .hover_border(t.p.accent)
        .hover_group()
        .child(text(label.to_owned()).font(t.font.t.meta).color(t.p.muted).group_color(t.p.text));
    helped(b, tooltip)
}

fn helped(b: El, tooltip: Option<&str>) -> El {
    match tooltip {
        Some(h) => b.help(h.to_owned()),
        None => b,
    }
}
