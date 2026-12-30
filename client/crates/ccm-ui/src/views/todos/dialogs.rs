//! What asks before unsaved text goes with a close, a quit or an update restart.

use crate::WindowShell;
use rune::{El, col, el, row, text};

use super::super::parts::{choice, dialog, filled_button, padded_scrolling, scrim};
use crate::state::todos::Exit;
use crate::state::{Leaving, TodosState};
use crate::tokens::{Theme, Tone, ems, size};

pub(super) fn exit(s: &TodosState, exit: &Exit, t: &Theme) -> El {
    let (save, drop) = match exit.leaving {
        Leaving::Close => ("Save & close", "Discard & close"),
        Leaving::Quit => ("Save & quit", "Discard & quit"),
        Leaving::Restart(_) => ("Save & restart", "Discard & restart"),
    };
    let title = "Save what you typed?";
    let lines = s.unsaved_says().into_iter().enumerate();
    let lines =
        lines.map(|(at, says)| text(says).key(format!("unsaved-{at}")).w_full().wrap_anywhere().font(t.font.control).color(t.p.text));
    let lines = col().key("unsaved").w_full().shrink().min_h(size::ZERO).gap(t.space.xs).children(lines);
    let discard = choice("exit-discard", drop, Tone::Danger, false, t).on_press(|w: &mut WindowShell| w.todos_mut().discard_and_leave());
    let stay = choice("exit-stay", "Keep editing", Tone::Text, false, t).on_press(|w: &mut WindowShell| w.todos_mut().stay());
    let save = filled_button("exit-save", save, Tone::Accent, t).autofocus().on_press(|w: &mut WindowShell| w.todos_mut().save_and_leave());
    let actions = row().w_full().gap(t.space.sm).center_y().child(discard).child(el().grow(size::FILL)).child(stay).child(save);
    let card = dialog("exit-prompt", "alertdialog", title, t.em(ems::SETTINGS), |w| w.todos_mut().stay(), t)
        .shrink()
        .min_h(size::ZERO)
        .child(text(title).key("exit-title").font(t.font.dialog_title).color(t.p.text))
        .child(padded_scrolling(lines, t))
        .child(actions);
    scrim("exit-scrim", card, t).padding(t.space.lg)
}
