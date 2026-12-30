//! Settings (⌘,): a scrim and a centred dialog whose body scrolls, in sections: Theme, Typography, Behavior, Sessions,
//! Integrations and About. Every change saves at once and restyles every window; Escape, ⌘, and the ✕ close it. The
//! body's right padding sits inside its scroll, so the scroll bar runs down the card's own right edge, clear of every
//! control.

mod about;
mod appearance;
mod controls;
mod sessions;

use crate::WindowShell;
use rune::{El, col, el, row, text};

use super::parts::{dialog, hairline, scrim, scrolling, tool};
use crate::state::State;
use crate::tokens::glyphs::CLOSE;
use crate::tokens::{Theme, bars, ems, size};

pub(super) fn settings(s: &State, t: &Theme) -> El {
    let close = tool("settings-close", "Close Settings", &CLOSE, t).on_press(|w: &mut WindowShell| w.session_mut().close_settings());
    let header = row()
        .w_full()
        .pr(t.space.lg + bars::CLASSIC_W)
        .center_y()
        .child(text("Settings").key("settings-title").font(t.font.dialog_title).color(t.p.text))
        .child(el().grow(size::FILL))
        .child(close);
    let body = col()
        .key("settings-body")
        .w_full()
        .shrink()
        .min_h(size::ZERO)
        .pr(t.space.lg)
        .gap(t.space.lg)
        .child(appearance::theme(s, t))
        .child(appearance::typography(s, t))
        .child(appearance::behavior(s, t))
        .child(sessions::section(s, t))
        .child(about::integrations(s, t))
        .child(about::about(s, t));
    let body = scrolling(body, t);
    let card = dialog("settings", "dialog", "Settings", t.em(ems::SETTINGS), |w: &mut WindowShell| w.session_mut().close_settings(), t)
        .pr(size::BORDER)
        .shrink()
        .min_h(size::ZERO);
    scrim("settings-scrim", card.gap(t.space.lg).child(header).child(body), t).padding(t.space.xl)
}

/// A titled part of the dialog, ruled off from the one above, its title in upper-case caption.
fn titled(key: &str, title: &str, t: &Theme) -> El {
    let title = text(title.to_uppercase()).key("section-title").pt(t.space.xs).font(t.font.section).color(t.p.muted);
    col().key(key).w_full().gap(t.space.sm).child(hairline(t)).child(title)
}

/// A named group inside a section.
fn subheading(title: &str, t: &Theme) -> El {
    text(title.to_owned()).font(t.font.control_strong).color(t.p.text).pt(t.space.xs)
}
