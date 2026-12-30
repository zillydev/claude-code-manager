//! The todo's text as it is edited in place. A draft remembers the text it started from; leaving its field saves it, and
//! the store refuses it if that text changed since. A draft is never replaced under the user: when the text it started
//! from changes on disk the two wait for a choice, and a save that fails keeps what was typed.
//!
//! | Draft | Then | Becomes |
//! |---|---|---|
//! | typed | its field is left or saved | sent |
//! | typed | the stored text changes | in conflict |
//! | sent | saved | gone, or typed again when more was typed meanwhile |
//! | sent | refused for a newer text | in conflict |
//! | sent | failed | typed, with why |
//! | in conflict | Keep mine | sent, over the text shown |
//! | in conflict | Load theirs | gone |

use std::collections::BTreeMap;

use ccm_domain::backend::todos::{TodoCommand, TodoItem};
use rune::{TextEdit, Tx};

use super::TodosState;
use super::acts::Asked;
use super::new::title_and_tags;
use crate::list::todos::{actor, clock};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Field {
    Title,
    Body,
    Note,
    /// The title of a sub-todo to add, under the parent's id.
    Sub,
}

impl Field {
    pub const ALL: [Field; 4] = [Field::Title, Field::Body, Field::Sub, Field::Note];

    /// The field's element.
    pub fn key(self) -> &'static str {
        match self {
            Field::Title => "todo-title-field",
            Field::Body => "todo-body-field",
            Field::Note => "todo-note-field",
            Field::Sub => "todo-sub-field",
        }
    }

    /// It adds something once Return is pressed, so leaving it saves nothing.
    pub fn waits(self) -> bool {
        matches!(self, Field::Note | Field::Sub)
    }

    /// What a sentence calls it.
    pub fn name(self) -> &'static str {
        match self {
            Field::Title => "title",
            Field::Body => "text",
            Field::Note => "note",
            Field::Sub => "sub-todo",
        }
    }

    fn stored(self, item: &TodoItem) -> &str {
        match self {
            Field::Title => &item.title,
            Field::Body => item.body.as_deref().unwrap_or_default(),
            Field::Note | Field::Sub => "",
        }
    }
}

/// The stored text a draft would write over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theirs {
    pub text: String,
    /// Who changed the todo last, and when: the store keeps no author per field.
    pub by: String,
    pub at: String,
}

#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub edit: TextEdit,
    base: String,
    /// The save that is out, and what it said.
    sent: Option<(u64, String)>,
    /// Saved, and waiting for a snapshot that shows it.
    landed: bool,
    pub theirs: Option<Theirs>,
    pub failed: Option<String>,
}

impl Draft {
    fn new(text: &str) -> Draft {
        Draft { edit: TextEdit::new(text), base: text.to_owned(), ..Draft::default() }
    }

    fn typed(&self) -> bool {
        self.edit.text.trim() != self.base.trim()
    }

    /// Losing it would lose something typed.
    fn unsaved(&self) -> bool {
        !self.landed && (self.typed() || self.sent.is_some())
    }

    pub fn saving(&self) -> bool {
        self.sent.is_some()
    }

    /// It waits for the user rather than for the store.
    pub fn stuck(&self) -> bool {
        self.theirs.is_some() || self.failed.is_some()
    }
}

#[derive(Default)]
pub struct Drafts {
    held: BTreeMap<(String, Field), Draft>,
    /// What a field edits when its draft left in the frame the key came.
    spare: TextEdit,
}

impl Drafts {
    pub fn get(&self, id: &str, field: Field) -> Option<&Draft> {
        self.held.get(&(id.to_owned(), field))
    }

    fn get_mut(&mut self, id: &str, field: Field) -> Option<&mut Draft> {
        self.held.get_mut(&(id.to_owned(), field))
    }

    fn drop_one(&mut self, id: &str, field: Field) {
        self.held.remove(&(id.to_owned(), field));
    }

    /// Whether anything typed for `id` is not stored.
    pub fn holds(&self, id: &str) -> bool {
        self.unsaved().any(|(of, ..)| of == id)
    }

    pub fn unsaved(&self) -> impl Iterator<Item = (&str, Field, &Draft)> {
        self.held.iter().filter(|(_, d)| d.unsaved()).map(|((id, field), d)| (id.as_str(), *field, d))
    }

    pub(super) fn forget(&mut self, id: &str) {
        self.held.retain(|(of, _), _| of != id);
    }

    pub(super) fn clear(&mut self) {
        self.held.clear();
    }
}

impl TodosState {
    pub fn draft(&self, field: Field) -> Option<&Draft> {
        self.drafts.get(self.selected_id()?, field)
    }

    /// The text a field's element edits.
    pub fn draft_edit(&mut self, field: Field) -> &mut TextEdit {
        let id = self.selected_id().map(str::to_owned).unwrap_or_default();
        match self.drafts.held.get_mut(&(id, field)) {
            Some(draft) => &mut draft.edit,
            None => &mut self.drafts.spare,
        }
    }

    pub fn has_drafts_on(&self, id: &str) -> bool {
        self.drafts.holds(id)
    }

    /// Whether the store takes an edit of `field` now: a finished todo is a record.
    pub fn editable(&self, field: Field) -> bool {
        self.selected().is_some_and(|i| field.waits() || i.done_at_ms.is_none())
    }

    /// E, or a press on the text: `field` as it is stored, in a field with the keyboard.
    pub fn edit(&mut self, field: Field) {
        if !self.editable(field) {
            return;
        }
        let Some(item) = self.selected() else { return };
        let (id, text) = (item.id.clone(), field.stored(item).to_owned());
        self.drilled = true;
        let draft = self.drafts.held.entry((id, field)).or_insert_with(|| Draft::new(&text));
        let end = draft.edit.text.len();
        draft.edit.set_selection(end, end);
        draft.edit.focused = true;
        // The page may be scrolled away from where they stand.
        if field.waits() {
            self.reveal = Some(field.key().to_owned());
            self.poll_soon();
        }
    }

    /// The user typed: what the last save said of it no longer holds.
    pub fn draft_typed(&mut self, field: Field, tx: &mut Tx) {
        if let Some(id) = self.selected_id().map(str::to_owned) {
            if let Some(draft) = self.drafts.get_mut(&id, field) {
                draft.failed = None;
                draft.landed = false;
            }
            self.find_conflict(&id, field);
        }
        tx.request_poll();
    }

    /// Leaving a field saves it; a note and a sub-todo wait for their Return, the empty field of one going away.
    pub fn field_left(&mut self, field: Field) {
        let Some(id) = self.selected_id().map(str::to_owned) else { return };
        if !field.waits() {
            self.save(&id, field);
        } else if field == Field::Sub && self.drafts.get(&id, field).is_some_and(|d| !d.unsaved()) {
            self.drafts.drop_one(&id, field);
        }
    }

    /// The selection or the pane is about to change under the todo's title and text: both are left, and so saved, while
    /// they still name it. One waiting for a choice keeps waiting.
    pub(super) fn leave_fields(&mut self) {
        let Some(id) = self.selected_id().map(str::to_owned) else { return };
        for field in [Field::Title, Field::Body] {
            if let Some(draft) = self.drafts.get_mut(&id, field).filter(|d| !d.stuck()) {
                draft.edit.focused = false;
                self.save(&id, field);
            }
        }
    }

    /// Escape: back to what is stored, a sub-todo given up. A note being written is kept, and what is on its way.
    pub fn revert(&mut self, field: Field, tx: &mut Tx) {
        if field != Field::Note
            && let Some(id) = self.selected_id().map(str::to_owned)
            && !(field == Field::Sub && self.draft(field).is_some_and(Draft::saving))
        {
            self.drafts.drop_one(&id, field);
        }
        tx.blur();
    }

    /// Stores `id`'s `field` as typed, unless it is stored already, on its way or waiting for a choice.
    pub(super) fn save(&mut self, id: &str, field: Field) {
        let Some(draft) = self.drafts.get(id, field) else { return };
        if draft.sent.is_some() || draft.landed || draft.theirs.is_some() {
            return;
        }
        let text = if field == Field::Body { draft.edit.text.trim_end().to_owned() } else { draft.edit.text.trim().to_owned() };
        // A title cannot be empty, so an emptied one is given up like an unchanged one.
        if !draft.typed() || field != Field::Body && text.is_empty() {
            if field != Field::Note {
                self.drafts.drop_one(id, field);
            }
            return;
        }
        let (id, base) = (id.to_owned(), draft.base.clone());
        let command = match field {
            Field::Title => TodoCommand::EditTitle { id: id.clone(), base, title: text.clone() },
            Field::Body => TodoCommand::EditBody { id: id.clone(), base: Some(base).filter(|b| !b.is_empty()), body: text.clone() },
            Field::Note => TodoCommand::Note { id: id.clone(), text: text.clone() },
            Field::Sub => match title_and_tags(&text) {
                (title, _) if title.is_empty() => return self.text_failed(&id, field, "Give it a title".to_owned()),
                (title, tags) => Self::sub_todo(&id, title, tags),
            },
        };
        let ask = self.ask(command, Asked::Text { id: id.clone(), field });
        if let Some(draft) = self.drafts.get_mut(&id, field) {
            draft.sent = Some((ask, text));
            draft.failed = None;
        }
    }

    /// The store took `id`'s `field`; what was typed since it went is a draft over it.
    pub(super) fn text_saved(&mut self, id: &str, field: Field) {
        let stored = self.item(id).map(|i| field.stored(i).to_owned());
        let Some(draft) = self.drafts.get_mut(id, field) else { return };
        let Some((_, text)) = draft.sent.take() else { return };
        if field.waits() {
            // What no longer starts with the note that went is another note, not a rest of it.
            if let Some(rest) = draft.edit.text.trim_start().strip_prefix(text.as_str()).map(|r| r.trim_start().to_owned()) {
                draft.edit.replace_text(rest);
            }
            if field == Field::Sub {
                // The field stands under the one just added, ready for the next while it has the keyboard.
                if draft.edit.focused {
                    self.reveal = Some(field.key().to_owned());
                    self.poll_soon();
                } else if !draft.typed() {
                    self.drafts.drop_one(id, field);
                }
            }
            return;
        }
        draft.base.clone_from(&text);
        if draft.typed() {
            if !draft.edit.focused {
                self.save(id, field);
            }
        } else if stored.as_ref() == Some(&text) && !draft.edit.focused {
            self.drafts.drop_one(id, field);
        } else {
            draft.landed = !draft.edit.focused;
        }
    }

    pub(super) fn text_failed(&mut self, id: &str, field: Field, why: String) {
        if let Some(draft) = self.drafts.get_mut(id, field) {
            draft.sent = None;
            draft.failed = Some(why);
        }
    }

    /// The store held a newer text than the draft started from.
    pub(super) fn text_refused(&mut self, current: &TodoItem, field: Field) {
        let theirs = self.theirs(current, field);
        if let Some(draft) = self.drafts.get_mut(&current.id, field) {
            draft.sent = None;
            draft.theirs = Some(theirs);
        }
    }

    pub(super) fn theirs(&self, item: &TodoItem, field: Field) -> Theirs {
        let by = actor(item.updated_by.as_ref(), self.projects(), |id| self.session(id)).text();
        Theirs { text: field.stored(item).to_owned(), by, at: clock(item.updated_at_ms, &|at| self.offset(at)) }
    }

    /// Marks `id`'s `field` in conflict while it is typed over a text that is no longer the stored one.
    fn find_conflict(&mut self, id: &str, field: Field) {
        if field.waits() {
            return;
        }
        let Some(item) = self.item(id) else { return };
        let stored = field.stored(item).to_owned();
        let theirs = self.theirs(item, field);
        let Some(draft) = self.drafts.get_mut(id, field).filter(|d| d.sent.is_none() && !d.landed) else { return };
        let clash = draft.typed() && stored != draft.base && stored.trim() != draft.edit.text.trim();
        draft.theirs = clash.then_some(theirs);
    }

    /// The backlog changed under the drafts.
    pub(super) fn follow_drafts(&mut self) {
        let held: Vec<(String, Field)> = self.drafts.held.keys().cloned().collect();
        for (id, field) in held {
            if self.drafts.get(&id, field).is_some_and(|d| d.landed) {
                self.drafts.drop_one(&id, field);
            } else {
                self.find_conflict(&id, field);
            }
        }
    }

    /// The selected todo's draft waiting for a choice, the title's first.
    pub fn stuck_draft(&self) -> Option<(Field, &Draft)> {
        Field::ALL.into_iter().find_map(|field| Some((field, self.draft(field).filter(|d| d.stuck())?)))
    }

    /// Saves mine over the text shown; one that changed again since is shown again.
    pub fn keep_mine(&mut self, field: Field) {
        let Some(id) = self.selected_id().map(str::to_owned) else { return };
        if let Some(draft) = self.drafts.get_mut(&id, field) {
            if let Some(theirs) = draft.theirs.take() {
                draft.base = theirs.text;
            }
            draft.failed = None;
        }
        self.save(&id, field);
    }

    pub fn load_theirs(&mut self, field: Field) {
        if let Some(id) = self.selected_id().map(str::to_owned) {
            self.drafts.drop_one(&id, field);
        }
        self.selection_moved();
    }

    /// Another todo is shown: it has a note field, and an untouched field left behind on the last one goes.
    pub(super) fn selection_moved(&mut self) {
        let selected = self.selected_id().map(str::to_owned);
        self.drafts.held.retain(|(id, _), d| Some(id) == selected.as_ref() || d.unsaved());
        if let Some(id) = selected {
            self.drafts.held.entry((id, Field::Note)).or_default();
        }
        self.want_shots();
    }
}
