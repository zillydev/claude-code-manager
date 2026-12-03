//! The Rename, Tags… and Note… editors: one modal at a time over a session, its draft here. Every write goes through a
//! `MetaCommand` applied to the shared catalog as it is sent, so every window shows it at once and a second edit before
//! the backend answers builds on the first; `Event::Meta` then brings the stored document back.

use ccm_domain::SessionId;
use ccm_domain::backend::MetaCommand;
use ccm_domain::backend::meta::TagDef;
use ccm_domain::naming::UNTITLED;
use rune::{Key, KeyEvent, TextEdit, Tx};

use super::State;
use super::overlays::Surface;
use crate::list::tags;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    /// The local alias, which names the session in every row and header; empty clears it.
    Rename,
    Tags,
    /// Free text; empty clears it.
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editor {
    pub session: SessionId,
    pub edit: Edit,
}

/// The open editor's field (the alias, the note, or the tag being typed), the highlighted tag suggestion, and whether
/// archived tags are suggested.
#[derive(Clone, Debug, Default)]
pub struct EditorState {
    pub draft: TextEdit,
    pub highlight: Option<usize>,
    pub show_archived: bool,
}

impl State {
    /// Opens `edit` over `session`, its field focused: Rename holds the alias (else the CLI's title) selected, Note the
    /// note with the caret at its end.
    pub fn open_editor(&mut self, session: SessionId, edit: Edit) {
        let meta = self.data.meta.sessions.get(session.as_str());
        let text = match edit {
            Edit::Rename => {
                let title = self.data.row(&session).map(|r| r.title.clone()).filter(|t| !t.is_empty() && t != UNTITLED);
                meta.and_then(|m| m.alias.clone()).or(title).unwrap_or_default()
            }
            Edit::Note => meta.and_then(|m| m.note.clone()).unwrap_or_default(),
            Edit::Tags => String::new(),
        };
        let mut draft = TextEdit::new(text);
        if edit == Edit::Rename {
            draft.set_selection(0, draft.text.len());
        }
        draft.focused = true;
        self.editing = EditorState { draft, ..EditorState::default() };
        self.overlays.close_where(|s| matches!(s, Surface::Editor(_)));
        self.overlays.open(Surface::Editor(Editor { session, edit }));
    }

    pub fn editor(&self) -> Option<&Editor> {
        self.overlays.layers().iter().rev().find_map(|l| match &l.surface {
            Surface::Editor(e) => Some(e),
            _ => None,
        })
    }

    pub fn close_editor(&mut self) {
        self.overlays.close_where(|s| matches!(s, Surface::Editor(_)));
    }

    /// Rename's and Note's Save: the trimmed text, or none when blank; nothing is written when it says what is stored.
    pub fn save_editor(&mut self) {
        let Some(Editor { session, edit }) = self.editor().cloned() else { return };
        self.close_editor();
        let typed = Some(self.editing.draft.text.trim().to_owned()).filter(|t| !t.is_empty());
        let meta = self.data.meta.sessions.get(session.as_str());
        let command = match edit {
            Edit::Rename => {
                let alias = meta.and_then(|m| m.alias.clone());
                let title = self.data.row(&session).map(|r| r.title.as_str());
                let unchanged = typed == alias || (alias.is_none() && typed.as_deref() == title);
                (!unchanged).then_some(MetaCommand::SetAlias { session, alias: typed })
            }
            Edit::Note => (typed != meta.and_then(|m| m.note.clone())).then_some(MetaCommand::SetNote { session, note: typed }),
            Edit::Tags => None,
        };
        if let Some(command) = command {
            self.shared.edit_meta(command);
        }
    }

    /// The tags on the open editor's session, as stored.
    pub fn editor_tags(&self) -> &[String] {
        self.editor().map_or(&[], |e| tags::tags_of(&self.data.meta, &e.session))
    }

    /// What the tag field suggests for what it holds.
    pub fn tag_suggestions(&self) -> Vec<&TagDef> {
        let Some(editor) = self.editor() else { return Vec::new() };
        tags::suggestions(&self.data.meta, &editor.session, &self.editing.draft.text, self.editing.show_archived)
    }

    /// Return in the tag field: the highlighted suggestion, else what was typed (a new name registers).
    pub fn add_typed_tag(&mut self) {
        let picked = self.editing.highlight.and_then(|at| self.tag_suggestions().get(at).map(|t| t.name.clone()));
        let typed = picked.unwrap_or_else(|| self.editing.draft.text.clone());
        self.add_tag(&typed);
    }

    pub fn add_tag(&mut self, name: &str) {
        let Some(editor) = self.editor() else { return };
        if let Some(command) = tags::add(&self.data.meta, &editor.session, name) {
            self.edit_meta(command);
        }
        self.editing.draft.clear();
        self.editing.highlight = None;
    }

    pub fn remove_tag(&mut self, name: &str) {
        let Some(editor) = self.editor() else { return };
        if let Some(command) = tags::remove(&self.data.meta, &editor.session, name) {
            self.edit_meta(command);
        }
    }

    /// Sends `command`, and takes this window's copy of the catalog at once, so the next edit builds on it.
    fn edit_meta(&mut self, command: MetaCommand) {
        self.shared.edit_meta(command);
        self.refresh();
    }

    pub fn toggle_archived_suggestions(&mut self) {
        self.editing.show_archived = !self.editing.show_archived;
        self.editing.highlight = None;
    }

    /// The tag field changed: no suggestion is highlighted until ↓.
    pub fn tag_query_changed(&mut self) {
        self.editing.highlight = None;
    }
}

/// The tag field's keys: ↑/↓ move through the suggestions, and Backspace in an empty field takes the last tag off.
pub fn on_tag_key(s: &mut State, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if s.editing.draft.is_composing() || ev.mods.cmd || ev.mods.alt || ev.mods.ctrl {
        return false;
    }
    let len = s.tag_suggestions().len();
    match &ev.key {
        Key::Down if len > 0 => s.editing.highlight = Some(s.editing.highlight.map_or(0, |at| (at + 1).min(len - 1))),
        Key::Up => s.editing.highlight = s.editing.highlight.and_then(|at| at.checked_sub(1)),
        Key::Backspace if s.editing.draft.text.is_empty() => {
            let Some(last) = s.editor_tags().last().cloned() else { return true };
            s.remove_tag(&last);
        }
        _ => return false,
    }
    true
}

/// The note field's keys: ⌘Return saves (plain Return breaks the line).
pub fn on_note_key(s: &mut State, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if matches!(ev.key, Key::Enter) && ev.mods.cmd && !s.editing.draft.is_composing() {
        s.save_editor();
        return true;
    }
    false
}
