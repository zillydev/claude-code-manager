//! The banner over a new workspace's box: its first send on its way, or why the workspace could not be made with the ways
//! on from there. The prompt stays in the box under either.

use crate::WindowShell;
use rune::{El, Tx, col, row, text};

use crate::state::State;
use crate::state::chat::lazy::LazyStep;
use crate::tokens::glyphs::Status;
use crate::tokens::glyphs::chat::TRIANGLE_ALERT;
use crate::tokens::{Theme, Tone, radii, size};
use crate::views::parts::{choice, dot, glyph};

pub(super) fn banner(s: &State, t: &Theme) -> Option<El> {
    Some(match s.lazy_step()? {
        LazyStep::Making { .. } => {
            let repo = s.lazy_start_facts().and_then(|f| f.repo);
            let clones = if s.lazy_clones() { " The first time clones it, which can take a while." } else { "" };
            let says = repo.map(|repo| format!("Opening {repo} in a new workspace…{clones}"));
            waiting(says.unwrap_or_else(|| "Making the workspace…".to_owned()), t)
        }
        LazyStep::Starting { .. } => waiting("Starting the session…".to_owned(), t),
        LazyStep::Failed { error } => failed(error, s.box_has_content(), s.lazy_restores(), t),
    })
}

fn waiting(says: String, t: &Theme) -> El {
    let says = text(says).key("lazy-waiting").grow(size::FILL).min_w(size::ZERO).wrap().font(t.font.t.meta).color(t.p.muted);
    row().role("status").w_full().px(t.space.xs).gap(t.space.sm).center_y().child(dot(Status::Running, size::ROW_DOT, t)).child(says)
}

/// What failed in its own words, what became of the prompt, then the ways on: `kept` when the box holds one to send again,
/// `restores` when it lacks some of the one that was pressed.
fn failed(error: &str, kept: bool, restores: bool, t: &Theme) -> El {
    let p = t.p;
    let title = text("Couldn’t create the workspace").key("lazy-title").grow(size::FILL).min_w(size::ZERO).wrap();
    let mark = glyph(&TRIANGLE_ALERT, size::TOOL_ICON).color(p.danger);
    let title = row().w_full().gap(t.space.sm).center_y().child(mark).child(title.font(t.font.name).color(p.text));
    let why = text(error.to_owned()).key("lazy-why").w_full().wrap_anywhere().selectable(true).selection_color(p.text_selection);
    let why = why.font(t.font.mono_control).color(p.danger);
    let note = if kept { "Nothing was sent. Your draft is below." } else { "Nothing was sent." };
    let note = text(note).key("lazy-note").w_full().wrap().font(t.font.t.meta).color(p.muted);
    let copied = error.to_owned();
    let again = || choice("lazy-again", "Try again", Tone::Text, true, t).on_press(|s: &mut WindowShell| _ = s.session_mut().submit(false));
    let copy =
        choice("lazy-copy", "Copy error", Tone::Text, false, t).on_press(move |_: &mut WindowShell, tx: &mut Tx| tx.copy(copied.clone()));
    let restore =
        || choice("lazy-restore", "Restore prompt", Tone::Text, false, t).on_press(|w: &mut WindowShell| w.session_mut().restore_pressed());
    let actions = row().key("lazy-actions").w_full().flex_wrap().gap(t.space.sm).center_y();
    let actions = actions.children(kept.then(again)).children(restores.then(restore)).child(copy);
    let gap = t.space.xs + t.space.xxs;
    let rest = col().w_full().pl(size::TOOL_ICON + t.space.sm).gap(gap).child(why).child(note).child(actions);
    col()
        .key("lazy-failed")
        .role("alert")
        .w_full()
        .padding(t.space.md)
        .gap(gap)
        .radius(radii::CARD)
        .fill(p.tag_fill(p.danger))
        .border(size::BORDER, p.tag_border(p.danger))
        .child(title)
        .child(rest)
}
