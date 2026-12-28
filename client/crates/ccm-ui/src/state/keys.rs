//! The keymap: every window shortcut in one place, reached from `AppSpec::on_key` while nothing has focus, from the
//! root's `on_key_preview` while something does, and from each modal surface's own preview (previews inside a modal
//! walk only its focused element's ancestors). Escape goes to the domain's resolver.

use ccm_domain::appearance;
use ccm_domain::machines::focus::escape::{StopChord, stop_chord};
use ccm_domain::marks::StepDir;
use rune::{Key, KeyEvent, Tx};

use super::State;
use super::sidebar::Tab;

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// ⌘1, ⌘2, ⌘4, ⌘5.
    Tab(Tab),
    /// ⌘3 and ⇧⌘F: the Find tab with its field focused.
    Find,
    /// ⌘B.
    ToggleSidebar,
    /// ⌘,: opens Settings, or closes it.
    Settings,
    /// ⌘P: opens the project selector, or closes it.
    ProjectPicker,
    /// ⌘J: opens the session's Workers popover, or closes it.
    Workers,
    /// ⌘N.
    NewWindow,
    /// ⌘.: stops the window's running turn.
    Stop,
    /// ⌘F: the in-session find bar, its field focused.
    FindInSession,
    /// ⌘G and ⇧⌘G: the find bar's next and previous match, wherever focus is.
    FindNext,
    FindPrevious,
    /// ⇧⌘D: the next appearance mode, wrapping.
    CycleMode,
    /// ⌘] and ⌘[: the transcript's next and previous mark, wrapping, outside text fields.
    NextMark,
    PreviousMark,
}

/// The ⌘ chord's character: the typed Latin letter, digit or punctuation, else the layout's base character, as
/// Rune's own `Chord` matching does, so ⌘B still works on a Cyrillic layout.
pub(super) fn chord(ev: &KeyEvent, key_base: Option<char>) -> Option<char> {
    if !ev.mods.cmd || ev.mods.alt {
        return None;
    }
    let typed = match &ev.key {
        Key::Command(c) => Some(*c),
        Key::Text(t) if t.chars().count() == 1 => t.chars().next(),
        _ => None,
    }?;
    let c = if typed.is_ascii_graphic() { typed } else { key_base? };
    Some(c.to_ascii_lowercase())
}

pub fn action(ev: &KeyEvent, key_base: Option<char>) -> Option<Action> {
    Some(match (chord(ev, key_base)?, ev.mods.shift) {
        ('1', false) => Action::Tab(Tab::Sessions),
        ('2', false) => Action::Tab(Tab::Bookmarks),
        ('3', false) | ('f', true) => Action::Find,
        ('4', false) => Action::Tab(Tab::Open),
        ('5', false) => Action::Tab(Tab::Automations),
        ('b', false) => Action::ToggleSidebar,
        (',', false) => Action::Settings,
        ('p', false) => Action::ProjectPicker,
        ('j', false) => Action::Workers,
        ('n', false) => Action::NewWindow,
        ('.', false) => Action::Stop,
        ('f', false) => Action::FindInSession,
        ('g', false) => Action::FindNext,
        ('g', true) => Action::FindPrevious,
        ('d', true) => Action::CycleMode,
        (']', false) => Action::NextMark,
        ('[', false) => Action::PreviousMark,
        _ => return None,
    })
}

/// `AppSpec::on_key`: only while nothing has focus, since a key a focused control passed on was already offered to
/// the router by the root's preview.
pub fn on_window_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    tx.focused().is_none() && route(s, ev, tx)
}

/// The root's `on_key_preview` and every modal surface's.
pub fn on_preview(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    route(s, ev, tx)
}

fn route(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let bare = !(ev.mods.cmd || ev.mods.alt || ev.mods.ctrl || ev.mods.shift);
    if matches!(&ev.key, Key::Escape) && bare {
        return s.escape(tx);
    }
    if s.lightbox_key(ev) {
        return true;
    }
    if let Some(handled) = s.pane_press(ev, tx) {
        return handled;
    }
    let Some(action) = action(ev, tx.key_base()) else { return false };
    s.run(action, tx)
}

impl State {
    /// Takes a shortcut's action; false when it had nothing to do and the key should go on.
    pub fn run(&mut self, action: Action, tx: &mut Tx) -> bool {
        match action {
            Action::Tab(tab) => self.show_tab(tab),
            Action::Find => {
                self.show_tab(Tab::Find);
                self.find.query.focused = true;
            }
            Action::ToggleSidebar => self.toggle_sidebar(),
            Action::Settings => self.toggle_settings(),
            Action::ProjectPicker => return self.toggle_project_picker(),
            Action::Workers => return self.toggle_workers(tx),
            Action::NewWindow => {
                self.open_window();
            }
            Action::Stop => return self.take(stop_chord(StopChord::CmdPeriod, &self.esc_snapshot_at(tx)), tx),
            Action::FindInSession => return self.open_find(tx),
            Action::FindNext => return self.find_step(true),
            Action::FindPrevious => return self.find_step(false),
            Action::CycleMode => self.set_mode(appearance::next(self.mode().id).id),
            Action::NextMark => return self.step_mark(StepDir::Next),
            Action::PreviousMark => return self.step_mark(StepDir::Prev),
        }
        true
    }
}

#[cfg(test)]
mod tests;
