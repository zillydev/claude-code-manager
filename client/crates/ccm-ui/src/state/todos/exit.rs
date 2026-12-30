//! Closing, quitting or restarting with something unsaved. Text in a field is saved as if its field were left; only what
//! cannot simply be saved (a note, a sub-todo or a new todo not added yet, a conflict, a refused save) is asked about.

use super::TodosState;
use super::drafts::Field;
use crate::state::Leaving;

/// What waits for this window's drafts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exit {
    pub leaving: Leaving,
    /// Every draft is on its way; the prompt shows only while this is false.
    pub saving: bool,
}

impl TodosState {
    /// A close would lose something typed here.
    pub fn unsaved(&self) -> bool {
        self.drafts.unsaved().next().is_some() || self.new.as_ref().is_some_and(super::NewTodo::typed)
    }

    /// What is unsaved, a line each, as the prompt lists it.
    pub fn unsaved_says(&self) -> Vec<String> {
        let titled = |id: &str| self.item(id).map_or_else(|| id.to_owned(), |i| i.title.clone());
        let drafts = self.drafts.unsaved().map(|(id, field, draft)| match field {
            Field::Note => format!("A note on “{}”", titled(id)),
            Field::Sub => format!("A sub-todo of “{}”", titled(id)),
            field if draft.theirs.is_some() => format!("The {} of “{}”, which changed meanwhile", field.name(), titled(id)),
            field => format!("The {} of “{}”", field.name(), titled(id)),
        });
        let new = self.new.as_ref().filter(|n| n.typed()).map(|n| match n.title.text.trim() {
            "" => "A new todo".to_owned(),
            title => format!("A new todo, “{title}”"),
        });
        drafts.chain(new).collect()
    }

    pub(crate) fn ask_leaving(&mut self, leaving: Leaving) {
        self.save_fields();
        let waits = self.new.as_ref().is_some_and(super::NewTodo::typed)
            || self.drafts.unsaved().any(|(_, field, d)| !d.saving() && (field.waits() || d.stuck()));
        self.exit = Some(Exit { leaving, saving: !waits });
        self.poll_soon();
    }

    fn save_fields(&mut self) {
        let held: Vec<(String, Field)> = self.drafts.unsaved().map(|(id, field, _)| (id.to_owned(), field)).collect();
        for (id, field) in held.into_iter().filter(|(_, field)| !field.waits()) {
            self.save(&id, field);
        }
    }

    /// Save: everything typed goes to the store, and the window leaves once it all landed.
    pub fn save_and_leave(&mut self) {
        self.save_fields();
        let waiting: Vec<(String, Field)> =
            self.drafts.unsaved().filter(|(_, f, _)| f.waits()).map(|(id, field, _)| (id.to_owned(), field)).collect();
        for (id, field) in waiting {
            self.save(&id, field);
        }
        if self.new.as_ref().is_some_and(super::NewTodo::typed) {
            self.create(false);
        }
        if let Some(exit) = &mut self.exit {
            exit.saving = true;
        }
        self.poll_soon();
    }

    pub fn discard_and_leave(&mut self) {
        self.drafts.clear();
        self.new = None;
        self.selection_moved();
        self.left = self.exit.take().map(|e| e.leaving);
        self.poll_soon();
    }

    pub fn stay(&mut self) {
        self.exit = None;
    }

    /// Leaves once nothing is unsaved, or asks after all when a save did not land.
    pub(super) fn settle_leaving(&mut self) -> bool {
        let Some(exit) = self.exit.as_ref().filter(|e| e.saving) else { return false };
        if !self.unsaved() {
            self.left = Some(exit.leaving.clone());
            self.exit = None;
            return true;
        }
        let out = self.drafts.unsaved().any(|(_, _, d)| d.saving()) || self.new.as_ref().is_some_and(super::NewTodo::saving);
        if out {
            return false;
        }
        let stuck = self.drafts.unsaved().next().map(|(id, ..)| id.to_owned());
        if let Some(exit) = &mut self.exit {
            exit.saving = false;
        }
        if let Some(id) = stuck {
            self.open(&id);
        }
        true
    }
}
