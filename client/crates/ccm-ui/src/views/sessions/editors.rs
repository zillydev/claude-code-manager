//! Tags… and Note…: a scrim and a card naming the session, its field focused. Note saves on ⌘Return (Return breaks the
//! line); Escape, the ✕, Cancel and a press outside close without saving. Rename's inline field, which takes the row's
//! name's place, is here too.

use crate::WindowShell;
use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{El, Tx, auto_grow, col, el, row, text};

use super::super::parts::{self, dialog, filled_button, name_text, scrim, text_button, tool};
use super::tag_editor;
use crate::state::State;
use crate::state::editors::on_note_key;
use crate::state::rename::on_rename_key;
use crate::state::{Edit, Editor};
use crate::tokens::glyphs::CLOSE;
use crate::tokens::{NOTE_LINES, Theme, Tone, ems, radii, size};

pub(in crate::views) fn editor(s: &State, editor: &Editor, t: &Theme) -> El {
    let name = s.data().name_of(&editor.session);
    let (key, title, body) = match editor.edit {
        Edit::Tags => ("tags-editor", "Tags", tag_editor::body(s, t)),
        Edit::Note => ("note-editor", "Note", note(s, t)),
    };
    let header = row()
        .w_full()
        .gap(t.space.sm)
        .center_y()
        .child(text(title).key("editor-title").font(t.font.dialog_title).color(t.p.text))
        .child(name_text(name.clone(), "editor-session", t.font.dialog_title).color(t.p.muted))
        .child(el().grow(size::FILL))
        .child(tool("editor-close", "Close without saving", &CLOSE, t).on_press(|w: &mut WindowShell| w.session_mut().close_editor()));
    let card =
        dialog(key, "dialog", format!("{title}: {name}"), t.em(ems::DIALOG), |w: &mut WindowShell| w.session_mut().close_editor(), t)
            .child(header)
            .child(body);
    scrim("editor-scrim", card, t)
}

/// The editor's field over its draft (`el`: a single-line field or a bare input), focus followed; the caller adds what
/// Return does.
pub(super) fn draft(el: El) -> El {
    el.w_full()
        .on_edit(|s: &mut WindowShell| &mut s.session_mut().editing.draft)
        .on_focus_change(|s: &mut WindowShell, focused: bool, _tx: &mut Tx| s.session_mut().focus_moved(KeyFocus::Other, focused))
}

/// Cancel and the main action, at the card's foot.
fn actions(cancel_key: &str, main: El, t: &Theme) -> El {
    let cancel = text_button(cancel_key, "Cancel", t).on_press(|w: &mut WindowShell| w.session_mut().close_editor());
    row().w_full().gap(t.space.sm).center_y().child(el().grow(size::FILL)).child(cancel).child(main)
}

/// The row's name as a field (`text-sm px-1.5 py-1`, edged in the accent): Return saves,
/// Escape or leaving it cancels.
pub(super) fn rename_field(s: &State, t: &Theme) -> El {
    parts::input(&s.renaming.draft, t.font.item, "rename-field", "Name", "Alias (leave empty to clear)", t)
        .single_line()
        .help("Names the session in this app only; its CLI keeps its own title.")
        .radius(radii::CONTROL)
        .fill(t.p.bg)
        .border(size::BORDER, t.p.accent)
        .on_edit(|s: &mut WindowShell| &mut s.session_mut().renaming.draft)
        .on_submit(|s: &mut WindowShell, _tx: &mut Tx| s.session_mut().save_rename())
        .on_input_key(|w: &mut WindowShell, ev, tx| on_rename_key(w.session_mut(), ev, tx))
        .on_focus_change(|s: &mut WindowShell, focused: bool, _tx: &mut Tx| s.session_mut().rename_focus(focused))
}

fn note(s: &State, t: &Theme) -> El {
    let says = "What is this session about? Empty clears the note.";
    let field = draft(parts::input(&s.editing.draft, t.font.control, "note-field", "Note", says, t))
        .on_submit(|s: &mut WindowShell, _tx: &mut Tx| s.session_mut().editing.draft.insert("\n"))
        .on_input_key(|w: &mut WindowShell, ev, tx| on_note_key(w.session_mut(), ev, tx));
    let save = filled_button("note-save", "Save", Tone::Accent, t)
        .label("Save (⌘Return)")
        .on_press(|w: &mut WindowShell| w.session_mut().save_editor());
    let grown = parts::boxed(parts::hard_scrolling(auto_grow(field, NOTE_LINES.0, NOTE_LINES.1), t), t);
    col().w_full().gap(t.space.sm).child(grown).child(actions("note-cancel", save, t))
}
