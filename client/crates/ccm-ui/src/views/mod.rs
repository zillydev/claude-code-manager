//! The window's view: a header naming the window, the notices a close guard or a link left, the
//! session list beside its detail, and the windows this one opened.

mod detail;
mod parts;
mod sessions;
mod windows;

use rune::{Cx, El, col, el, row, text};

use crate::state::{LinkOutcome, State};
use crate::tokens::{Palette, Tone, font, palette, size, spacing};

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let p = palette(cx.system_dark());
    let mut root = col().key("root").w_full().h_full().fill(p.bg).padding(spacing::LG).gap(spacing::MD).child(header(s, p));
    if let Some(notice) = s.close_notice() {
        root = root.child(parts::notice("close-notice", notice, Tone::Busy, p));
    }
    match s.link() {
        Some(LinkOutcome::Opened(id)) => root = root.child(parts::notice("deep-link", &format!("Opened session {id}"), Tone::Text, p)),
        Some(LinkOutcome::Refused(why)) => root = root.child(parts::notice("deep-link", &format!("Link refused: {why}"), Tone::Busy, p)),
        None => {}
    }
    if let Some(error) = s.load_error() {
        root = root.child(parts::notice("load-error", error, Tone::Busy, p));
    }
    if !s.opened().is_empty() {
        root = root.child(windows::opened(s, p));
    }
    root.child(
        row().key("body").w_full().grow(size::FILL).min_h(size::ZERO).gap(spacing::MD).child(sessions::list(s, p)).child(detail::pane(
            s,
            cx.system_dark(),
            p,
        )),
    )
}

/// Every window open across the app; a window leaves the list when Rune runs its `on_close`.
fn open_keys(s: &State) -> String {
    let keys: Vec<String> = s.open_window_keys().iter().map(ToString::to_string).collect();
    if keys.is_empty() { "Open: none".to_owned() } else { format!("Open: {}", keys.join(", ")) }
}

fn header(s: &State, p: Palette) -> El {
    let number = match s.window_number() {
        Some(n) => format!("native window {n}"),
        None => "no native window".to_owned(),
    };
    row()
        .key("header")
        .w_full()
        .gap(spacing::MD)
        .center_y()
        .child(text(crate::TITLE).key("app-title").font(font::TITLE).color(p.text))
        .child(text(format!("Window {}", s.key())).key("window-key").font(font::CAPTION).color(p.muted))
        .child(text(number).key("window-number").font(font::CAPTION).color(p.muted))
        .child(text(open_keys(s)).key("window-keys").font(font::CAPTION).color(p.muted))
        .child(el().grow(size::FILL))
        .child(parts::button("new-window", "New window", p).on_press(|s: &mut State| {
            s.open_window();
        }))
}
