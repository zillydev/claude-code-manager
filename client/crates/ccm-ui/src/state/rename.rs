//! Rename, inline as Tauri's `SessionRow` does it: the row's name turns into a field holding the alias, else the CLI's
//! auto-generated title, selected to type over. Return saves it as the alias (empty clears it); Escape, or focus leaving
//! the field, cancels. The write goes through `MetaCommand::SetAlias`, applied to the shared catalog as it is sent.

use ccm_domain::SessionId;
use ccm_domain::backend::MetaCommand;
use ccm_domain::machines::focus::escape::KeyFocus;
use ccm_domain::naming::UNTITLED;
use rune::{Key, KeyEvent, TextEdit, Tx};

use super::State;

/// The row being renamed, if any, and its field.
#[derive(Clone, Debug, Default)]
pub struct Renaming {
    pub session: Option<SessionId>,
    pub draft: TextEdit,
}

impl State {
    /// Turns `session`'s row name into its field, focused, holding the alias, else the CLI's title, all selected.
    pub fn start_rename(&mut self, session: SessionId) {
        self.close_editor();
        let alias = self.data.meta.sessions.get(session.as_str()).and_then(|m| m.alias.clone());
        let title = self.data.row(&session).map(|r| r.title.clone()).filter(|t| !t.is_empty() && t != UNTITLED);
        let mut draft = TextEdit::new(alias.or(title).unwrap_or_default());
        // Selected from its end back, so a long title shows its start, as a native field's select-all does.
        draft.set_selection(draft.text.len(), 0);
        draft.focused = true;
        self.renaming = Renaming { session: Some(session), draft };
    }

    pub fn renaming(&self) -> Option<&SessionId> {
        self.renaming.session.as_ref()
    }

    pub fn cancel_rename(&mut self) {
        self.renaming.session = None;
        // The field unmounts with the row's name back, so it never reports losing focus.
        self.focus_moved(KeyFocus::EscLocal, false);
    }

    /// Return in the field: the trimmed text as the alias, or none when blank; nothing is written when it says what the
    /// row already shows (the alias, or with none, the CLI's title), unless a regenerated title is out (a fork's quiet
    /// one included), which the written alias ends so the typed name stands.
    pub fn save_rename(&mut self) {
        let Some(session) = self.renaming.session.clone() else { return };
        self.cancel_rename();
        let typed = Some(self.renaming.draft.text.trim().to_owned()).filter(|t| !t.is_empty());
        let alias = self.data.meta.sessions.get(session.as_str()).and_then(|m| m.alias.clone());
        let title = self.data.row(&session).map(|r| r.title.as_str());
        let unchanged = typed == alias || (alias.is_none() && typed.as_deref() == title);
        if unchanged && !self.data.title_out(&session) {
            return;
        }
        self.shared.edit_meta(MetaCommand::SetAlias { session, alias: typed });
    }

    /// The field's `on_focus_change`: Escape stays the field's while it has focus, and leaving it cancels.
    pub fn rename_focus(&mut self, focused: bool) {
        self.focus_moved(KeyFocus::EscLocal, focused);
        if !focused {
            self.cancel_rename();
        }
    }
}

/// The field's keys: Escape cancels (the resolver passes it on while focus is `EscLocal`).
pub fn on_rename_key(s: &mut State, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    if matches!(ev.key, Key::Escape) && !s.renaming.draft.is_composing() {
        s.cancel_rename();
        return true;
    }
    false
}
