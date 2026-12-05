//! Rename, Tags… and Note…: a scrim and a card naming the session, its field focused. Rename saves on Return, Note on
//! ⌘Return (Return breaks the line); Escape, the ✕, Cancel and a press outside close without saving.

use ccm_domain::machines::focus::escape::KeyFocus;
use rune::{El, Tx, auto_grow, col, el, row, text};

use super::super::parts::{self, dialog, filled_button, name_text, scrim, text_button, tool};
use super::tag_editor;
use crate::state::State;
use crate::state::editors::on_note_key;
use crate::state::{Edit, Editor};
use crate::tokens::glyphs::CLOSE;
use crate::tokens::{NOTE_LINES, Theme, Tone, ems, size};

pub(in crate::views) fn editor(s: &State, editor: &Editor, t: &Theme) -> El {
    let name = s.data().name_of(&editor.session);
    let (key, title, body) = match editor.edit {
        Edit::Rename => ("rename-editor", "Rename", rename(s, t)),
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
        .child(tool("editor-close", "Close without saving", &CLOSE, t).on_press(State::close_editor));
    let card = dialog(key, "dialog", format!("{title}: {name}"), t.em(ems::DIALOG), State::close_editor, t).child(header).child(body);
    scrim("editor-scrim", card, t)
}

/// The editor's field over its draft (`el`: a single-line field or a bare input), focus followed; the caller adds what
/// Return does.
pub(super) fn draft(el: El) -> El {
    el.w_full()
        .on_edit(|s: &mut State| &mut s.editing.draft)
        .on_focus_change(|s: &mut State, focused: bool, _tx: &mut Tx| s.focus_moved(KeyFocus::Other, focused))
}

/// Cancel and the main action, at the card's foot.
fn actions(cancel_key: &str, main: El, t: &Theme) -> El {
    let cancel = text_button(cancel_key, "Cancel", t).on_press(State::close_editor);
    row().w_full().gap(t.space.sm).center_y().child(el().grow(size::FILL)).child(cancel).child(main)
}

fn hint(says: &str, t: &Theme) -> El {
    text(says.to_owned()).key("editor-hint").wrap().w_full().font(t.font.control).color(t.p.muted)
}

fn rename(s: &State, t: &Theme) -> El {
    let field = draft(parts::field(&s.editing.draft, t.font.control, "rename-field", "Name", "Name this session", t))
        .on_submit(|s: &mut State, _tx: &mut Tx| s.save_editor());
    let save = filled_button("rename-save", "Save", Tone::Accent, t).on_press(State::save_editor);
    col()
        .w_full()
        .gap(t.space.sm)
        .child(field)
        .child(hint("Names the session in this app only; its CLI keeps its own title. Empty clears it.", t))
        .child(actions("rename-cancel", save, t))
}

fn note(s: &State, t: &Theme) -> El {
    let says = "What is this session about? Empty clears the note.";
    let field = draft(parts::input(&s.editing.draft, t.font.control, "note-field", "Note", says, t))
        .on_submit(|s: &mut State, _tx: &mut Tx| s.editing.draft.insert("\n"))
        .on_input_key(on_note_key);
    let save = filled_button("note-save", "Save", Tone::Accent, t).label("Save (⌘Return)").on_press(State::save_editor);
    let grown = parts::boxed(parts::hard_scrolling(auto_grow(field, NOTE_LINES.0, NOTE_LINES.1), t), t);
    col().w_full().gap(t.space.sm).child(grown).child(actions("note-cancel", save, t))
}
