//! The `/` menu under a command word in the box (ranked rows, ↑/↓, Enter runs one, Tab completes it); it and the model
//! panel (`model`) are never open at once.

use ccm_domain::backend::chat::SendMode;

use crate::chat::keys::Press;
use crate::chat::slash::{self, Row, SlashKey, active_row, complete, ghost, menu_query, rank, slash_key, step_row, with_command};
use crate::state::State;

/// The `/` menu while it is open: the row ↑/↓ moved to, for the query it was moved under.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Slash {
    pub moved: Option<(String, String)>,
}

impl State {
    /// The commands the `/` menu offers for the shown session.
    pub fn slash_rows(&self) -> Vec<Row> {
        let (Some(_), Some(provider)) = (self.chat(), self.chat_provider()) else { return Vec::new() };
        let Some(list) = self.chat_commands() else { return Vec::new() };
        slash::menu_rows(&list, provider).into_iter().cloned().collect()
    }

    /// The command word the caret is in, while the `/` menu is open.
    pub fn slash_query(&self) -> Option<&str> {
        self.chat.slash.as_ref()?;
        menu_query(&self.chat.draft.text, self.chat.draft.range().1)
    }

    /// The open menu's rows for its query, ranked, each with the alias it matched by, and the highlighted one's name.
    pub fn slash_ranked(&self) -> (Vec<(Row, Option<String>)>, Option<String>) {
        let (rows, Some(query), Some(provider)) = (self.slash_rows(), self.slash_query(), self.chat_provider()) else {
            return (Vec::new(), None);
        };
        let refs: Vec<&Row> = rows.iter().collect();
        let ranked = rank(&refs, query);
        let moved = self.chat.slash.as_ref().and_then(|s| s.moved.as_ref()).map(|(q, n)| (q.as_str(), n.as_str()));
        let active = active_row(&ranked, query, moved, provider).map(str::to_owned);
        (ranked.into_iter().map(|r| (r.row.clone(), r.alias.map(str::to_owned))).collect(), active)
    }

    /// The user edited the box: the `/` menu opens while the caret is in a leading command word and the CLI is parked on
    /// no card (a typed `/co` is then the card's write-in), and closes otherwise.
    pub fn slash_follow(&mut self) {
        let card = self.chat().is_some_and(|c| c.lock.head().is_some());
        let open = !card && menu_query(&self.chat.draft.text, self.chat.draft.range().1).is_some();
        match (open, self.chat.slash.is_some()) {
            (true, false) => {
                self.chat.model = None;
                self.chat.tasks = None;
                self.chat.stash = None;
                self.chat.slash = Some(Slash::default());
            }
            (false, true) => self.chat.slash = None,
            _ => {}
        }
    }

    /// Whichever of the dock's popovers is open closes.
    pub(in crate::state) fn close_dock_menus(&mut self) {
        self.close_slash();
        self.close_model_menu();
        self.close_tasks();
        self.close_stash();
    }

    pub fn close_slash(&mut self) -> bool {
        self.chat.slash.take().is_some()
    }

    /// The pointer moved onto row `name`: it is the highlighted row for this query, as ↑/↓ would leave it.
    pub fn slash_hover(&mut self, name: &str) {
        let query = self.slash_query().unwrap_or_default().to_owned();
        if let Some(slash) = self.chat.slash.as_mut() {
            slash.moved = Some((query, name.to_owned()));
        }
    }

    /// The argument hint drawn after the caret once the box holds exactly `/name `.
    pub fn slash_ghost(&self) -> Option<String> {
        self.chat()?;
        let list = self.chat_commands()?;
        ghost(&self.chat.draft.text, self.chat.draft.range().1, &list.rows).map(str::to_owned)
    }

    /// A key while the `/` menu is open; false when it goes on to the box.
    pub(super) fn slash_press(&mut self, p: &Press) -> bool {
        let (ranked, active) = self.slash_ranked();
        let in_word = self.slash_query().is_some();
        let Some(key) = slash_key(p, in_word, active.is_some()) else { return false };
        match key {
            SlashKey::Step(down) => {
                let names: Vec<&str> = ranked.iter().map(|(r, _)| r.name.as_str()).collect();
                let query = self.slash_query().unwrap_or_default().to_owned();
                if let (Some(next), Some(slash)) = (step_row(&names, active.as_deref(), down), self.chat.slash.as_mut()) {
                    slash.moved = Some((query, next.to_owned()));
                }
                true
            }
            SlashKey::Pick(mode) => {
                let Some(name) = active else { return false };
                self.pick_slash(&name, mode);
                true
            }
            SlashKey::Complete => {
                let name = active.or_else(|| ranked.first().map(|(r, _)| r.name.clone()));
                if let Some(name) = name {
                    let text = complete(&self.chat.draft.text, &name);
                    self.set_box(text);
                }
                true
            }
            SlashKey::Close => {
                self.chat.slash = None;
                false
            }
        }
    }

    /// A row run from the `/` menu (Enter or a click): the box's command word becomes it and the box is sent in `mode`.
    pub fn pick_slash(&mut self, name: &str, mode: SendMode) {
        let text = with_command(&self.chat.draft.text, name);
        self.set_box(text);
        drop(self.submit_as(mode, false));
    }
}
