//! The main pane on the canvas: the notices a refused link or a failed command left, then the open session's header
//! bar, its find bar and banners over the reading column its transcript draws in, a new session's bar over where it
//! starts, or the empty state when no session is open.

use rune::{El, col, row, text};

use super::parts::{glyph, hairline, notice};
use super::{header, lineage, transcript};
use crate::state::State;
use crate::tokens::glyphs::{FOLDER, SESSIONS};
use crate::tokens::{Theme, Tone, size};

pub(super) fn main(s: &State, t: &Theme) -> El {
    let mut pane = col().key("main").grow(size::FILL).min_w(size::ZERO).h_full().fill(t.p.bg);
    let mut notices = col().key("notices").w_full().gap(t.space.xs);
    if let Some(why) = s.link_refused() {
        notices = notices.child(notice("deep-link", &format!("Link refused: {why}"), Tone::Warning, Some(State::dismiss_link), t));
    }
    if let Some(failure) = s.load_error() {
        notices = notices.child(notice("load-error", &failure.to_string(), Tone::Danger, None, t));
    }
    pane = pane.child(notices.px(t.space.md));
    match (s.active(), s.fresh_session()) {
        (Some(r), _) => {
            let pane = match lineage::banner(s, t) {
                Some(banner) => pane.child(banner).child(hairline(t)),
                None => pane,
            };
            let pane = pane.child(header::header(s, r, t)).child(hairline(t));
            let pane = match transcript::find_bar::bar(s, t) {
                Some(bar) => pane.child(bar).child(hairline(t)),
                None => pane,
            };
            pane.children(transcript::banners::banners(s, t)).child(transcript::transcript(s, t))
        }
        (None, Some((provider, cwd))) => pane.child(header::fresh(provider, cwd, t)).child(hairline(t)).child(fresh_body(cwd, t)),
        (None, None) => pane.child(empty(s, t)),
    }
}

/// What a new session's pane says under its header until the first prompt writes it.
fn fresh_body(cwd: &str, t: &Theme) -> El {
    let folder = row()
        .key("session-cwd")
        .w_full()
        .gap(t.space.xs)
        .center_y()
        .child(glyph(&FOLDER, size::META_ICON).color(t.p.muted))
        .child(text(cwd.to_owned()).key("value").shrink().truncate().font(t.font.mono_small).color(t.p.text));
    col()
        .key("new-session-body")
        .w_full()
        .px(t.space.lg)
        .py(t.space.md)
        .gap(t.space.xs)
        .child(folder)
        .child(text("It starts with its first prompt.").key("new-session-hint").font(t.font.control).color(t.p.muted))
}

fn empty(s: &State, t: &Theme) -> El {
    let (title, hint) = if s.rows().is_empty() {
        ("No sessions yet", "Sessions appear here as Claude Code and Antigravity write them.")
    } else {
        ("No session open", "Pick a session in the sidebar (⌘1).")
    };
    col()
        .key("empty-state")
        .w_full()
        .grow(size::FILL)
        .min_h(size::ZERO)
        .center()
        .gap(t.space.sm)
        .child(glyph(&SESSIONS, size::EMPTY_ICON).color(t.p.dim))
        .child(text(title).key("empty-title").font(t.font.name).color(t.p.muted))
        .child(text(hint).key("empty-hint").font(t.font.control).color(t.p.muted))
}
