//! The card an archive refused for open todos opens on its row: the todos to finish, move or release right there, then
//! Archive now once nothing is left. Archiving again runs every other check as it stands then.

use rune::{Key, KeyEvent, Tx};

use super::{Inline, Refusal};
use crate::state::board::{On, RowState};
use crate::state::session_todos::row_key;
use crate::state::{State, keys};
use crate::tokens::ARCHIVE_ROWS;

impl State {
    pub(in crate::state) fn card_open(&self) -> bool {
        let inline = self.menu.picker.inline.as_ref();
        self.picker_open() && matches!(inline, Some((_, Inline::Refused { why: Refusal::Todos(_), .. })))
    }

    /// Nothing the card listed is still open.
    pub fn card_cleared(&self) -> bool {
        self.board().is_some_and(|b| b.on == On::Card && b.open() == 0)
    }

    /// Todos were dealt with or came back: the card's default button is lit again, whichever that is now.
    pub(in crate::state) fn card_moved(&mut self) {
        if let Some((_, Inline::Refused { why: Refusal::Todos(_), force })) = &mut self.menu.picker.inline {
            *force = false;
        }
    }

    /// The card's rows in order, less what it folds; once cleared it folds nothing.
    fn card_rows(&self) -> Vec<String> {
        let Some(board) = self.board() else { return Vec::new() };
        let group = |own: bool| {
            let shown = if self.card_cleared() || board.whole[usize::from(!own)] { usize::MAX } else { ARCHIVE_ROWS };
            board.group(own).take(shown).map(|r| r.id.clone())
        };
        group(true).chain(group(false)).collect()
    }

    /// Its keys; false for one the picker or the window takes. `second` is whether the second button is lit.
    pub(super) fn blocked_key(&mut self, project: &str, second: bool, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if keys::chord(ev, tx.key_base()) == Some('z') && !ev.mods.shift {
            self.undo_todo();
            return true;
        }
        if ev.mods.cmd || ev.mods.alt || ev.mods.ctrl {
            return false;
        }
        match &ev.key {
            Key::Down | Key::Up => {
                let shown = self.card_rows();
                if let Some(id) = self.board_mut().and_then(|b| b.step(matches!(ev.key, Key::Down), &shown)) {
                    tx.scroll_into_view(row_key(&id));
                }
            }
            Key::Tab | Key::Left | Key::Right => {
                if let Some((_, Inline::Refused { force, .. })) = &mut self.menu.picker.inline {
                    *force = !second;
                }
            }
            Key::Enter => match (self.card_cleared(), second) {
                (true, false) => self.archive_project(project, false),
                (false, true) => self.archive_project(project, true),
                (true, true) | (false, false) => self.leave_inline(),
            },
            Key::Text(t) => return self.board_letter(t, tx),
            _ => return false,
        }
        true
    }

    /// The groups the card still holds open, for what Archive anyway says it does.
    pub fn card_holds(&self) -> [usize; 2] {
        let open = |own| self.board().map_or(0, |b| b.group(own).filter(|r| !matches!(r.state, RowState::Settled { .. })).count());
        [open(true), open(false)]
    }
}
