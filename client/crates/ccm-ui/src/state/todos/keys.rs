//! A Todos window's keys. Plain letters act on the selected todo and yield to any field; ⌘ chords work everywhere. The
//! topmost surface takes a key first: the exit prompt, the lightbox, a menu, the keys sheet, the new-todo dialog.

use rune::{Key, KeyEvent, Tx};

use super::drafts::Field;
use super::menu::{Action, MenuKind};
use super::new::{NEW_BODY, NEW_TITLE};
use super::picker::Purpose;
use super::{Stop, TodosState};
use crate::state::keys::chord;

pub const SEARCH: &str = "todos-search";
pub const KEYS_TITLE: &str = "Keys in a Todos window";

/// The ⌘/ sheet's rows.
pub const TODO_KEYS: [(&str, &str); 23] = [
    ("↑ / ↓, K / J", "Move through todos"),
    ("← / →", "Fold or unfold a space, repo or todo. ← on a sub-todo goes to its parent"),
    ("Enter", "Open a todo or toggle a space or repo"),
    ("Esc", "Back from a field, then from the todo, then clear the search"),
    ("N", "New todo"),
    ("X", "Mark done, or reopen a finished todo"),
    ("⌘Z", "Undo the last done, reopen, move, release or tag change"),
    ("E", "Edit the title; Tab goes on to the text"),
    ("A", "Add a note"),
    ("S", "Add a sub-todo; Enter adds it and starts the next"),
    ("T", "Tags"),
    ("C", "Claim for a workspace, or release"),
    ("B", "Add a blocker"),
    ("M", "Move to another space, repo or workspace"),
    ("F", "Filter by tag"),
    ("/ or ⌘F", "Search titles, text, notes, tags, ids and file names"),
    ("⌘1, ⌘2", "Open, Done"),
    ("⌘P", "Choose what this window lists; ⌘⇧A shows archived work there"),
    ("⌘K", "Every action on the todo"),
    ("⌘Enter", "Save the text you are editing; create a new todo, with ⇧ and start another"),
    ("⌘T", "New Todos window"),
    ("⌘N", "New Session window"),
    ("⌘/", "This list"),
];

/// Whether the keyboard is in a text field of this window.
fn in_field(tx: &Tx) -> bool {
    let fields = [SEARCH, NEW_TITLE, NEW_BODY, Field::Title.key(), Field::Body.key(), Field::Note.key(), Field::Sub.key()];
    tx.focused().is_some_and(|key| fields.contains(&key))
}

impl TodosState {
    pub(crate) fn key_pressed(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let bare = !(ev.mods.cmd || ev.mods.alt || ev.mods.ctrl || ev.mods.shift);
        let escape = matches!(ev.key, Key::Escape) && bare;
        if self.exit.as_ref().is_some_and(|e| !e.saving) {
            if escape {
                self.stay();
            }
            return escape;
        }
        if let Some((lightbox, px)) = self.files.shown() {
            if escape {
                self.files.close();
                return true;
            }
            return lightbox.key(ev, px);
        }
        if self.menu.is_some() {
            return self.menu_key(ev, tx);
        }
        if self.picker.is_some() {
            return self.picker_key(ev, tx);
        }
        let chorded = chord(ev, tx.key_base());
        if self.keys_open {
            let closes = escape || chorded == Some('/');
            self.keys_open &= !closes;
            return closes;
        }
        if self.new.is_some() {
            return self.new_key(ev, tx);
        }
        match (chorded, ev.mods.shift) {
            (Some(c), false) => return self.chord_pressed(c, tx),
            (Some(_), true) => return false,
            (None, _) => {}
        }
        // A field reads its own Escape; everything typed is its text.
        if in_field(tx) || ev.mods.cmd || ev.mods.alt || ev.mods.ctrl {
            return false;
        }
        self.plain_pressed(ev, tx)
    }

    fn chord_pressed(&mut self, c: char, tx: &mut Tx) -> bool {
        match c {
            '1' => self.show_tab(false),
            '2' => self.show_tab(true),
            'p' => {
                self.undrill();
                self.open_picker(Purpose::View);
            }
            'f' => self.find(),
            'k' => self.open_menu(MenuKind::Actions),
            '/' => self.keys_open = true,
            'z' if !in_field(tx) => self.undo(),
            _ => return false,
        }
        true
    }

    fn plain_pressed(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        // On a control Tab reached, Return and Space are that control's.
        let on_control = tx.focused().is_some();
        match &ev.key {
            Key::Down => self.step(true, tx),
            Key::Up => self.step(false, tx),
            Key::Right => return self.fold_key(true),
            Key::Left => return self.fold_key(false),
            Key::Enter if !on_control => match self.list.cursor().cloned() {
                Some(Stop::Todo(id)) => self.open(&id),
                Some(Stop::Fold(of)) => self.toggle_fold(&of),
                None => return false,
            },
            Key::Escape => return self.back(tx),
            Key::Text(t) => return self.letter(t, tx),
            _ => return false,
        }
        true
    }

    fn letter(&mut self, typed: &str, tx: &mut Tx) -> bool {
        let action = match typed.to_lowercase().as_str() {
            "j" => return self.stepped(true, tx),
            "k" => return self.stepped(false, tx),
            "n" => return self.did(Self::open_new),
            "/" => return self.did(Self::find),
            "f" => {
                self.undrill();
                self.open_menu(MenuKind::TagFilter);
                return true;
            }
            "x" => Action::Finish,
            "e" => Action::Title,
            "a" => Action::Note,
            "s" => Action::Sub,
            "t" => Action::Tags,
            "b" => Action::Blocker,
            "c" => Action::Claim,
            "m" => Action::Move,
            _ => return false,
        };
        if self.selected().is_none() {
            return false;
        }
        self.run(action, tx);
        true
    }

    fn did(&mut self, act: fn(&mut Self)) -> bool {
        act(self);
        true
    }

    fn stepped(&mut self, down: bool, tx: &mut Tx) -> bool {
        self.step(down, tx);
        true
    }

    /// / and ⌘F: the search field, over the list.
    pub fn find(&mut self) {
        self.undrill();
        self.finding = true;
        self.search.focused = true;
    }

    /// Escape with no field: out of the todo, then the search goes.
    fn back(&mut self, tx: &mut Tx) -> bool {
        if tx.focused().is_some() {
            tx.blur();
        } else if self.drilled {
            self.undrill();
        } else if self.searching() {
            self.clear_search();
        } else {
            return false;
        }
        true
    }

    pub fn clear_search(&mut self) {
        self.search.clear();
        self.finding = false;
        self.search_changed();
    }

    /// The new todo's: Return in the title and ⌘Return anywhere create it, ⇧⌘Return creates it and starts another.
    fn new_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        match &ev.key {
            Key::Enter if ev.mods.cmd => self.create(ev.mods.shift),
            Key::Enter if !ev.mods.shift && tx.focused() == Some(NEW_TITLE) => self.create(false),
            Key::Escape => self.drop_new(),
            _ => return false,
        }
        true
    }
}
