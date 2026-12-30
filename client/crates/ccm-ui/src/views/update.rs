//! The sidebar's footer notice of an installed update: ready with Restart, ready but waiting on running turns, the
//! restart under way, or a restart that failed with Retry. Each sits under every tab's pane, so the transcript never moves.

use crate::WindowShell;
use rune::{El, col, el, row, text};

use super::parts::{button, filled_button, hairline, text_button, tool};
use crate::state::State;
use crate::tokens::glyphs::CLOSE;
use crate::tokens::{Theme, Tone, radii, size};
use crate::update::{BuildIdentity, UpdateState};

/// `<version> · build <build> (<commit>)`, as the notice's tooltip and Settings → About name a build.
pub(super) fn describe(id: &BuildIdentity) -> String {
    format!("{} · build {} ({})", id.version, id.build, id.commit)
}

pub(super) fn notice(s: &State, t: &Theme) -> Option<El> {
    let line = match s.update().notice()? {
        UpdateState::Current => return None,
        UpdateState::Ready { target, blocked_reason: None } => ready(target, t),
        UpdateState::Ready { target, blocked_reason: Some(reason) } => blocked(target, reason, t),
        UpdateState::Restarting => bar("update-restarting", t).child(title("Restarting…", Tone::Muted, t)),
        UpdateState::Failed { target, reason } => failed(target, reason, t),
    };
    Some(col().key("update-notice").w_full().child(hairline(t)).child(line))
}

fn bar(key: &str, t: &Theme) -> El {
    row().key(key).role("status").w_full().px(t.space.sm).py(t.space.xs).gap(t.space.sm).center_y()
}

fn title(says: &str, tone: Tone, t: &Theme) -> El {
    text(says.to_owned()).key("update-title").font(t.font.control_strong).color(t.p.tone(tone))
}

fn dismiss(on: fn(&mut WindowShell), t: &Theme) -> El {
    tool("update-dismiss", "Dismiss", &CLOSE, t).help("Hide until a newer build is installed").on_press(on)
}

fn ready(target: &BuildIdentity, t: &Theme) -> El {
    let restart = filled_button("update-restart", "Restart", Tone::Accent, t)
        .py(t.space.xxs)
        .on_press(|w: &mut WindowShell, tx: &mut rune::Tx| w.restart_for_update(tx));
    bar("update-ready", t)
        .help(format!("Restart into {}", describe(target)))
        .child(title("Update ready", Tone::Text, t))
        .child(el().grow(size::FILL))
        .child(restart)
        .child(dismiss(|w: &mut WindowShell| w.session_mut().dismiss_update_pill(), t))
}

/// The notice's title over `why`, wrapping under it, beside the controls.
fn explained(key: &str, head: El, why: &str, t: &Theme) -> El {
    let why = text(why.to_owned()).key("update-reason").wrap().w_full().font(t.font.hint).color(t.p.muted);
    bar(key, t).child(col().grow(size::FILL).min_w(size::ZERO).gap(t.space.xxs).child(head).child(why))
}

fn blocked(target: &BuildIdentity, reason: &str, t: &Theme) -> El {
    explained("update-blocked", title("Update ready", Tone::Muted, t), reason, t)
        .help(describe(target))
        .child(dismiss(|w: &mut WindowShell| w.session_mut().dismiss_update_pill(), t))
}

fn failed(target: &BuildIdentity, reason: &str, t: &Theme) -> El {
    let retry =
        text_button("update-retry", "Retry", t).py(t.space.xxs).on_press(|w: &mut WindowShell, tx: &mut rune::Tx| w.restart_for_update(tx));
    explained("update-failed", title("Update failed", Tone::Warning, t), reason, t)
        .help(describe(target))
        .child(retry)
        .child(dismiss(|w: &mut WindowShell| w.session_mut().dismiss_update_failure(), t))
}

/// Settings → About's Restart: the accent's filled button, or a bordered one that cannot be pressed while `blocked`.
pub(super) fn restart_button(blocked: bool, t: &Theme) -> El {
    const LABEL: &str = "Restart to update";
    if blocked {
        button(
            row().key("about-restart").label(LABEL).px(t.space.md).py(t.space.xs).radius(radii::CONTROL).border(size::BORDER, t.p.border),
        )
        .disabled(true)
        .child(text(LABEL).font(t.font.control).color(t.p.dim))
    } else {
        filled_button("about-restart", LABEL, Tone::Accent, t).on_press(|w: &mut WindowShell, tx: &mut rune::Tx| w.restart_for_update(tx))
    }
}
