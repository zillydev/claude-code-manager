//! The dock's two menus, one open at a time: the `/` menu under a command word in the box (ranked rows, ↑/↓, Enter runs
//! one, Tab completes it) and the model menu (⌥P, `/model`, `/effort`): a row picked for this session or as the
//! provider's default stores the pick and tells the host what changes.

use ccm_domain::backend::composer::{ComposerCommand, default_key, session_key};

use crate::chat::keys::Press;
use crate::chat::model::{
    self, Menu, MenuAction, ModelRow, Part, Scope, Shown, choice, commands, current_row, default_pick, menu_key, menu_rows, modes, pick_of,
    reduce, strip, visible_count,
};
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
        let (Some(chat), Some(provider)) = (self.chat(), self.chat_provider()) else { return Vec::new() };
        let Some(list) = slash::list(chat.info.as_ref(), chat.own_info) else { return Vec::new() };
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

    /// The user edited the box: the `/` menu opens while the caret is in a leading command word and no card waits (a
    /// typed `/co` is then the card's write-in), and closes otherwise.
    pub fn slash_follow(&mut self) {
        let card = self.chat().is_some_and(|c| c.lock.head().is_some());
        let open = !card && menu_query(&self.chat.draft.text, self.chat.draft.range().1).is_some();
        match (open, self.chat.slash.is_some()) {
            (true, false) => {
                self.chat.model = None;
                self.chat.slash = Some(Slash::default());
            }
            (false, true) => self.chat.slash = None,
            _ => {}
        }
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
        let chat = self.chat()?;
        let list = slash::list(chat.info.as_ref(), chat.own_info)?;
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
            SlashKey::Pick { ctrl } => {
                let Some(name) = active else { return false };
                self.pick_slash(&name, ctrl);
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

    /// A row run from the `/` menu (Enter or a click): the box's command word becomes it and the box is sent; ⌃ sends it
    /// now when a turn runs.
    pub fn pick_slash(&mut self, name: &str, ctrl: bool) {
        let text = with_command(&self.chat.draft.text, name);
        self.set_box(text);
        let running = self.chat().is_some_and(|c| c.busy());
        if ctrl && running { self.send_now(true) } else { drop(self.submit(false)) }
    }

    /// The model menu's rows for the shown session, and the model that answers now.
    pub fn model_rows(&self) -> (Vec<ModelRow>, Shown) {
        let shown = self.model_shown();
        let models = self.chat().and_then(|c| c.info.as_ref()).map(|i| i.models.as_slice()).unwrap_or_default();
        (menu_rows(models, shown.model.as_deref()), shown)
    }

    /// What answers the shown session next: its host's settings, else its stored pick, else the CLI's default.
    pub fn model_shown(&self) -> Shown {
        let (Some(id), Some(provider)) = (self.active.as_ref(), self.chat_provider()) else { return Shown::default() };
        let doc = self.shared.composer_doc();
        let applied = self.chat().filter(|c| c.hosted()).map(|c| &c.settings);
        let default_model = self.chat().and_then(|c| c.info.as_ref()).and_then(|i| i.default_model.clone());
        Shown { default_model, ..model::shown(provider, applied, doc.pick_for(&session_key(id), provider)) }
    }

    /// ⌥P, the chip, `/model` or `/effort`: the model menu opens on the session's row (the `/` menu closes).
    pub fn open_model_menu(&mut self, part: Part) {
        let (rows, shown) = self.model_rows();
        let models = self.chat().and_then(|c| c.info.as_ref()).map(|i| i.models.clone()).unwrap_or_default();
        let current = current_row(&rows, &models, shown.model.as_deref());
        self.chat.slash = None;
        self.chat.model = Some(Menu::open(&rows, current, part));
    }

    /// The chip: the menu opens with the box focused, so its keys reach it, or closes.
    pub fn toggle_model_menu(&mut self) {
        if self.chat.model.take().is_none() {
            self.chat.draft.focused = true;
            self.open_model_menu(Part::Model);
        }
    }

    /// A level pressed on the model menu's strip: it shows, and a pick takes it, as ←/→ stepping to it would.
    pub fn model_level(&mut self, level: String) {
        if let Some(menu) = self.chat.model.as_mut() {
            menu.stepped = Some(level);
        }
    }

    pub fn close_model_menu(&mut self) -> bool {
        self.chat.model.take().is_some()
    }

    /// A key while the model menu is open; false when it goes on to the box.
    pub(super) fn model_press(&mut self, p: &Press) -> bool {
        let Some(menu) = self.chat.model.clone() else { return false };
        let (rows, shown) = self.model_rows();
        let Some(action) = menu_key(p, &menu, &rows, &shown) else { return false };
        let handled = action.handled();
        if matches!(action, MenuAction::Close { .. } | MenuAction::Pick { .. }) {
            self.chat.held.hold(p);
        }
        self.model_action(action);
        handled
    }

    /// One of the model menu's actions: a press on a row, its level, More or "This session only" lands here too.
    pub fn model_action(&mut self, action: MenuAction) {
        let (Some(menu), Some(provider)) = (self.chat.model.clone(), self.chat_provider()) else { return };
        let (rows, shown) = self.model_rows();
        match action {
            MenuAction::Close { .. } => self.chat.model = None,
            MenuAction::Pick { row, scope } => self.pick_model(&menu, row, scope),
            other => {
                let modes = modes(provider, self.chat().and_then(|c| c.info.as_ref()));
                let levels = |at: usize| rows.get(at).map(|r| model::levels(provider, r, &modes).to_vec()).unwrap_or_default();
                let visible = visible_count(&rows, menu.more);
                self.chat.model = Some(reduce(&menu, &other, strip(provider), &levels, &shown, visible));
            }
        }
    }

    /// Row `row` picked: the session's pick stored (and, as the default, the provider's but for `max`), and the host
    /// told what changes; the menu closes.
    fn pick_model(&mut self, menu: &Menu, row: usize, scope: Scope) {
        let (Some(id), Some(provider)) = (self.active.clone(), self.chat_provider()) else { return };
        let (rows, shown) = self.model_rows();
        let modes = modes(provider, self.chat().and_then(|c| c.info.as_ref()));
        let Some(levels) = rows.get(row).map(|r| model::levels(provider, r, &modes).to_vec()) else { return };
        let Some(choice) = choice(menu, row, &rows, &levels, provider, scope, &shown) else { return };
        let key = session_key(&id);
        let doc = self.shared.composer_doc();
        let pick = pick_of(doc.picks.get(&key), &choice, provider, self.shared.now_ms());
        self.shared.compose(ComposerCommand::SetPick { key, pick: Some(pick.clone()) });
        if scope == Scope::Default
            && let Some(saved) = default_pick(&pick)
        {
            self.shared.compose(ComposerCommand::SetPick { key: default_key(provider), pick: Some(saved) });
        }
        for command in commands(&choice, &pick, &levels, &shown, provider) {
            self.send_chat(command);
        }
        self.chat.model = None;
    }
}
