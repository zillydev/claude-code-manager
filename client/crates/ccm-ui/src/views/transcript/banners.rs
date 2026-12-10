//! The notices round the transcript (`Transcript.tsx`, `CommitResultBanner.tsx`). Under the header: a branch view's
//! frozen banner with `Back to current branch`, and a jump that missed (a message the mode hides, with `Show in
//! Default mode`; one on a rewound branch, with `Show this branch`). At the top of the transcript: the session this
//! window's fork just made, with its resume command to copy, or why the fork failed. A session this client only reads
//! (Codex's) says so under the header, with the command that carries it on.

use ccm_domain::CODEX_READ_ONLY;
use ccm_domain::jump::Located;
use rune::{El, Tx, col, row, text};

use crate::state::{Copied, State, resume_command};
use crate::tokens::transcript::BOTTOM_RULE;
use crate::tokens::{Theme, radii, size};
use crate::views::parts::button;

/// The banners under the header (and the find bar), top to bottom.
pub fn banners(s: &State, t: &Theme) -> Vec<El> {
    let tv = s.transcript_view();
    let mut out = Vec::new();
    if tv.branch().is_some() {
        let says = "Showing a branch this session rewound away from. It ends here, and new turns go to the current branch.";
        let back = action("branch-back", "Back to current branch", t).on_press(State::back_to_current);
        out.push(banner("branch-banner", says, true, vec![back], t));
    }
    if let Some(miss) = tv.miss() {
        let (says, go) = match miss.located {
            Located::ModeHidden => (
                format!("That message is hidden by {} mode.", s.mode().name),
                action("miss-default", "Show in Default mode", t).on_press(State::show_in_default),
            ),
            _ => (
                "That message is on a branch this session rewound away from.".to_owned(),
                action("miss-branch", "Show this branch", t).on_press(State::show_branch),
            ),
        };
        out.push(banner("miss-banner", &says, false, vec![go, dismiss("miss-dismiss", t).on_press(State::dismiss_miss)], t));
    }
    if let Some(r) = s.active().filter(|r| !r.provider.writes()) {
        let says = format!("{CODEX_READ_ONLY}. To carry it on, run {} in a terminal.", resume_command(r.provider, &r.id));
        out.push(banner("read-only-banner", &says, false, Vec::new(), t));
    }
    out
}

/// What this window's last fork came to, over the open session's first row: the session it made (while open), or
/// why it failed (while its source is open).
pub fn fork(s: &State, t: &Theme) -> Option<El> {
    let p = t.p;
    if let Some(why) = s.fork_failed() {
        return Some(text(why.to_owned()).key("fork-error").wrap().w_full().font(t.font.t.meta).color(p.danger).pb(t.space.sm));
    }
    let r = s.fork_made().and_then(|id| s.data().row(id))?;
    let done = text("✓ New session created").font(t.font.t.bubble).color(p.assistant);
    let head = row().w_full().justify_between().center_y().child(done).child(dismiss("fork-dismiss", t).on_press(State::dismiss_fork));
    let command = text(resume_command(r.provider, &r.id))
        .key("fork-command")
        .selectable(true)
        .selection_color(p.text_selection)
        .font(t.font.t.meta)
        .color(p.text);
    let code = col()
        .key("fork-command-box")
        .grow(size::FILL)
        .min_w(size::ZERO)
        .px(t.space.sm)
        .py(t.space.xs)
        .radius(radii::CONTROL)
        .border(size::BORDER, p.border)
        .fill(p.bg)
        .scroll_x()
        .child(command);
    let copy = action("fork-copy", if s.copied(Copied::Resume) { "copied ✓" } else { "copy" }, t)
        .on_press(|s: &mut State, tx: &mut Tx| s.copy_resume(tx));
    let line = row().w_full().pt(t.space.xs).gap(t.space.sm).center_y().child(code).child(copy);
    let boxed = col()
        .key("fork-banner")
        .role("status")
        .w_full()
        .px(t.space.lg)
        .py(t.space.md)
        .fill(p.surface)
        .border_sides(BOTTOM_RULE, p.accent)
        .child(head)
        .child(line);
    Some(boxed)
}

/// A banner's box (`mx-4 mb-2 px-3 py-2 rounded border`, the border in the accent for an `accent` one): what it says,
/// dim, and its buttons at the right.
fn banner(key: &str, says: &str, accent: bool, buttons: Vec<El>, t: &Theme) -> El {
    let p = t.p;
    let edge = if accent { p.accent } else { p.border };
    let says = text(says.to_owned()).key("text").wrap().grow(size::FILL).min_w(size::ZERO).font(t.font.t.meta).color(p.muted);
    let buttons = row().gap(t.space.sm).center_y().children(buttons);
    let line = row()
        .key(key)
        .role("status")
        .w_full()
        .px(t.space.md)
        .py(t.space.sm)
        .gap(t.space.md)
        .center_y()
        .radius(radii::CONTROL)
        .border(size::BORDER, edge)
        .fill(p.surface)
        .child(says)
        .child(buttons);
    col().w_full().px(t.space.lg).pb(t.space.sm).child(line)
}

/// A banner's button (`px-2 py-1 rounded border`, the accent's border under the pointer).
fn action(key: &str, says: &str, t: &Theme) -> El {
    let p = t.p;
    button(row().key(key).label(says).px(t.space.sm).py(t.space.xs).radius(radii::CONTROL).border(size::BORDER, p.border))
        .hover_border(p.accent)
        .child(text(says.to_owned()).font(t.font.t.meta).color(p.text))
}

/// `dismiss`: plain dim text, the text colour under the pointer.
fn dismiss(key: &str, t: &Theme) -> El {
    button(row().key(key).label("Dismiss").hover_group()).child(text("dismiss").font(t.font.t.meta).color(t.p.muted).group_color(t.p.text))
}
