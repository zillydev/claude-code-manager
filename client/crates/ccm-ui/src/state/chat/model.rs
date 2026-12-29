//! The ⌥P panel over the chip (⌥P, the chip, `/model`, `/effort`): every change is the shown session's at once (its
//! pick stored and told to its host, which core keeps for the next start while none runs), ⌘↵ saves the session's
//! choice and provider as the default for new sessions, and on a start screen Tab (⇧Tab) shows the next (previous)
//! provider's tab, whose choice is stored apart (`start_key`) until the first send. A list by vendor narrows to what is
//! typed or pasted, which Esc clears before it closes the panel.

use ccm_core::Command;
use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatInfo, ModelChoice};
use ccm_domain::backend::composer::{ComposerCommand, Pick, default_key};
use rune::Tx;

use crate::chat::keys::Press;
use crate::chat::model::search::typed;
use crate::chat::model::vendors::{Heights, groups};
use crate::chat::model::{
    self, Change, Menu, MenuAction, ModelRow, Shown, current_row, default_text, live, menu_key, menu_rows, reduce, saved, searched,
};
use crate::state::State;
use crate::state::chat::reveal::model_row;
use crate::state::shared::Ran;

impl State {
    pub(crate) fn chat_models(&self) -> &[ModelChoice] {
        self.chat_info().map(|i| i.models.as_slice()).unwrap_or_default()
    }

    /// The models listed for the shown session's CLI, including unhosted sessions and rewound branches.
    pub fn shown_models(&self) -> &[ModelChoice] {
        let own = self.chat().and_then(|c| c.info.as_ref());
        let info = own.or_else(|| self.data.info_on(&self.active_machine(), self.shown_provider()?));
        info.map(|i| i.models.as_slice()).unwrap_or_default()
    }

    /// The panel's rows for the shown session, and what answers it now.
    pub fn model_rows(&self) -> (Vec<ModelRow>, Shown) {
        let shown = self.model_shown();
        (menu_rows(self.chat_models(), shown.model.as_deref()), shown)
    }

    /// What the shown session's own file says it last ran on (`model::ran`); none on a start screen or a rewound branch.
    /// The row of one that keeps its settings itself says so too, and what it was switched to since.
    pub(in crate::state) fn ran_pick(&self) -> Option<Pick> {
        if self.start_tab().is_some() {
            return None;
        }
        if self.chat_provider().is_some_and(Provider::keeps_settings) {
            let row = self.data.row(self.active.as_ref()?)?;
            return Some(model::ran_on(row.model.as_deref()?, row.effort.as_deref(), self.chat_models()));
        }
        let transcript = self.transcript().filter(|t| t.branch.is_none() && Some(&t.session) == self.active.as_ref())?;
        model::ran(&transcript.turns, self.chat_models())
    }

    /// `ran_pick` for a send: `Opening` while the shown session's transcript has not landed and still may.
    pub(super) fn ran_for_send(&self) -> Ran {
        let opening = self.chat.fresh.is_none() && self.transcript.loading() && self.transcript.session() == self.active.as_ref();
        if opening { Ran::Opening } else { Ran::Known(self.ran_pick()) }
    }

    /// What answers the shown session next: the change its host has not answered yet, else its host's settings, else
    /// its stored pick (a start screen's tab's), else what it last ran on, else the provider's default pick, else the
    /// CLI's default.
    pub fn model_shown(&self) -> Shown {
        let (Some(key), Some(provider)) = (self.pick_key(), self.chat_provider()) else { return Shown::default() };
        let doc = self.shared.composer_doc();
        let hosted = self.chat().filter(|c| c.hosted());
        // The fold as it is now: a press earlier in this frame may have set it.
        let chosen = hosted.and(self.active.as_ref()).and_then(|id| self.shared.chat_now(id)).and_then(|c| c.chosen.clone());
        let default_model = self.chat_info().and_then(|i| i.default_model.clone());
        let mut shown = match &chosen {
            Some(pick) => model::chosen(pick),
            None => {
                let ran = self.ran_pick();
                let new = self.active.as_ref().is_none_or(|id| self.data.created.contains_key(id));
                model::shown(provider, hosted.map(|c| &c.settings), doc.pick_for(&key, provider, ran.as_ref(), new))
            }
        };
        // Codex's configured thread model can differ from model/list's default, and OpenCode's levels are each model's own.
        // Replay picks with the model offering the level.
        if matches!(provider, Provider::Codex | Provider::OpenCode) && shown.model.is_none() {
            shown.model.clone_from(&default_model);
        }
        Shown { default_model, ..shown }.normalized(provider, self.chat_models()).with_model_defaults(provider, self.chat_models())
    }

    /// `model_rows` with the row ticked as the shown session's model.
    pub fn model_panel(&self) -> (Vec<ModelRow>, Option<usize>, Shown) {
        let (rows, shown) = self.model_rows();
        let ticked = current_row(&rows, shown.model.as_deref(), shown.default_model.as_deref());
        (rows, ticked, shown)
    }

    /// The open panel's lit place (`Menu::lit`).
    pub fn model_lit(&self) -> Option<usize> {
        let (rows, ticked, _) = self.model_panel();
        self.chat.model.as_ref()?.lit(&rows, ticked)
    }

    /// The chip's words; `narrow` keeps only the model.
    pub fn chat_chip(&self, narrow: bool) -> String {
        if self.chat_provider().is_none() {
            return String::new();
        }
        model::chip_text(self.chat_models(), &self.model_shown(), narrow)
    }

    /// The footer's provider and what a new session of it starts on (`ui.default_new_provider` and its saved pick).
    pub fn model_default(&self) -> (Provider, String) {
        let provider = self.config().ui.default_new_provider;
        let info: Option<&ChatInfo> = match self.chat_provider() {
            Some(p) if p == provider => self.chat_info(),
            _ => self.data.info_on(&self.active_machine(), provider),
        };
        let doc = self.shared.composer_doc();
        (provider, default_text(provider, doc.picks.get(&default_key(provider)), info))
    }

    /// ⌥P, the chip, `/model` or `/effort`: the panel opens on the session's row (the `/` menu closes).
    pub fn open_model_menu(&mut self) {
        self.chat.slash = None;
        self.chat.tasks = None;
        self.chat.stash = None;
        self.chat.model = Some(Menu::default());
        // So `model_composed` takes back only what comes in from here on.
        self.chat.draft.break_history_group();
    }

    /// The chip: the panel opens with the box focused, so its keys reach it, or closes.
    pub fn toggle_model_menu(&mut self) {
        if self.chat.model.take().is_none() {
            self.chat.draft.focused = true;
            self.open_model_menu();
        }
    }

    pub fn close_model_menu(&mut self) -> bool {
        self.chat.model.take().is_some()
    }

    /// A press on a vendor's header stays there: its fill hides the row scrolled under it from the eye only.
    pub fn keep_model_menu(&mut self) {}

    /// Esc: what is typed in the search line goes first, then the panel.
    pub(in crate::state) fn escape_model_menu(&mut self) -> bool {
        if !self.chat.model.as_ref().is_some_and(Menu::narrows) {
            return self.close_model_menu();
        }
        self.model_action(MenuAction::Query(String::new()));
        true
    }

    /// ⌘V over a list by vendor: text goes to its search line; anything else is the box's and closes the panel.
    pub(super) fn model_paste(&mut self, text: &str) -> bool {
        let Some(menu) = self.chat.model.as_ref().filter(|_| searched(&self.model_rows().0)) else { return false };
        if text.trim().is_empty() {
            self.close_model_menu();
            return false;
        }
        let query = typed(menu.kept(), text);
        self.model_action(MenuAction::Query(query));
        true
    }

    /// The box took text while the panel is open, as an input method writes to the focused field: over a list by vendor it
    /// moves to the search line, and any other panel closes, as it does on a letter typed. True when it left the box.
    pub(super) fn model_composed(&mut self) -> bool {
        let Some(menu) = &self.chat.model else { return false };
        if !searched(&self.model_rows().0) {
            self.close_model_menu();
            return false;
        }
        let mut before = self.chat.draft.clone();
        before.undo();
        let (from, to) = before.range();
        let after = &self.chat.draft.text;
        // Where the text written over the selection ends, by what follows it.
        let end = (after.len() + to).saturating_sub(before.text.len());
        let Some(written) = after.get(from..end).filter(|w| !w.is_empty() && before.text != *after) else { return false };
        let query = typed(menu.kept(), written);
        self.chat.draft.amend_text(before.text.as_str());
        self.model_action(MenuAction::Query(query));
        true
    }

    /// The panel with nothing typed is laid out `h` high where `max_h` fits.
    pub fn model_laid(&mut self, h: f32, max_h: Option<f32>) {
        let filled = max_h.is_some_and(|max| h > max - LAID_SLACK);
        self.chat.model_h = Some(if filled { f32::INFINITY } else { h });
    }

    /// The list by vendor is laid out `room` high: it scrolls to its lit row.
    pub fn model_list_laid(&self, room: f32, heights: Heights, tx: &mut Tx) {
        let Some(menu) = &self.chat.model else { return };
        let (rows, ticked, _) = self.model_panel();
        let groups = groups(&rows, &menu.listed(&rows, ticked));
        let first = menu.lit(&rows, ticked).and_then(|lit| heights.opens_on(&groups, room, lit));
        let group = first.and_then(|first| groups.iter().find(|g| g.rows.contains(&first)));
        if let (Some(first), Some(group)) = (first, group) {
            tx.scroll_key_to(model_row(first), heights.header(group));
        }
    }

    /// A key while the panel is open; false when it goes on to the box.
    pub(super) fn model_press(&mut self, p: &Press) -> bool {
        let Some(menu) = self.chat.model.clone() else { return false };
        let (rows, ticked, shown) = self.model_panel();
        let Some(action) = menu_key(p, &menu, &rows, ticked, &shown) else { return false };
        let handled = action.handled();
        if matches!(action, MenuAction::Close { .. } | MenuAction::Pick(_) | MenuAction::SaveDefault) {
            self.chat.held.hold(p);
        }
        self.model_action(action);
        handled
    }

    /// One of the panel's actions: a press on a row, a level, the toggle, More or the footer's button lands here too.
    pub fn model_action(&mut self, action: MenuAction) {
        let Some(menu) = self.chat.model.clone() else { return };
        match action {
            MenuAction::Close { .. } => self.chat.model = None,
            MenuAction::Pick(row) => {
                self.change_model(&Change::Model(row));
                self.chat.model = None;
            }
            MenuAction::Step(up) => self.change_model(&Change::Step(up)),
            MenuAction::Effort(level) => self.change_model(&Change::Effort(level)),
            MenuAction::Ultracode => self.change_model(&Change::Ultracode),
            MenuAction::Fast => self.change_model(&Change::Fast),
            MenuAction::SaveDefault => {
                self.save_model_default();
                self.chat.model = None;
            }
            MenuAction::Tab { back } => match self.start_tab() {
                Some(tab) => self.model_tab(next_tab(&self.start_tabs(), tab, back)),
                None if menu.narrows() => self.model_action(MenuAction::Query(String::new())),
                None => {}
            },
            own @ (MenuAction::Swallow | MenuAction::Highlight(_) | MenuAction::More | MenuAction::Query(_) | MenuAction::Mark(_)) => {
                let (rows, ticked, _) = self.model_panel();
                self.chat.model = Some(reduce(&menu, &own, &rows, ticked));
            }
        }
    }

    /// The start screen's provider tabs: each provider its machine runs.
    pub fn start_tabs(&self) -> Vec<Provider> {
        let machine = self.active_machine();
        Provider::ALL.into_iter().filter(|p| self.data.runs(&machine, *p)).collect()
    }

    /// The user turns a start screen's panel to `provider`'s tab, on its row; the draft stays as it is.
    pub fn model_tab(&mut self, provider: Provider) {
        self.show_start_tab(provider);
        self.shared.send_on(&self.active_machine(), Command::ChooseProvider { provider });
        if self.chat.model.is_some() {
            self.open_model_menu();
        }
    }

    /// `change` made to the shown session: its pick stored (a start screen's under its tab, sent at the first send),
    /// and the session's host told, or core, which keeps it for the next start while no host runs.
    fn change_model(&mut self, change: &Change) {
        let Some(key) = self.pick_key() else { return };
        let (rows, ticked, shown) = self.model_panel();
        let Some(made) = live(change, &rows, ticked, &shown, self.shared.now_ms()) else { return };
        self.shared.compose(ComposerCommand::SetPick { key, pick: Some(made.pick.clone()) });
        let Some(id) = self.active.clone().filter(|_| self.start_tab().is_none()) else { return };
        if self.chat().is_some_and(|c| c.hosted()) {
            self.shared.chosen(&id, made.pick);
        }
        made.commands.into_iter().for_each(|command| self.send_chat(command));
    }

    /// ⌘↵: new sessions start on the shown session's provider and all its panel shows chosen.
    fn save_model_default(&mut self) {
        let Some(provider) = self.chat_provider() else { return };
        let (rows, ticked, shown) = self.model_panel();
        let pick = saved(&rows, ticked, &shown, self.shared.now_ms());
        self.shared.compose(ComposerCommand::SetPick { key: default_key(provider), pick: Some(pick) });
        if provider != self.config().ui.default_new_provider {
            self.save_settings(|c| c.ui.default_new_provider = provider);
        }
    }
}

/// Rounding in a height as laid out.
const LAID_SLACK: f32 = 0.5;

/// The one of `tabs` after `provider` (before it when `back`), wrapping.
fn next_tab(tabs: &[Provider], provider: Provider, back: bool) -> Provider {
    let at = tabs.iter().position(|p| *p == provider).unwrap_or(0);
    let count = tabs.len().max(1);
    let step = if back { count - 1 } else { 1 };
    tabs.get((at + step) % count).copied().unwrap_or(provider)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Provider::{Agy, Claude, Codex, OpenCode};

    #[test]
    fn tab_and_shift_tab_walk_the_tabs_wrapping() {
        let walk = |tabs: &[Provider], back| tabs.iter().map(|p| next_tab(tabs, *p, back)).collect::<Vec<_>>();
        assert_eq!(walk(&Provider::ALL, false), [Agy, Codex, OpenCode, Claude]);
        assert_eq!(walk(&Provider::ALL, true), [OpenCode, Claude, Agy, Codex]);
        let older = [Claude, Agy, Codex];
        assert_eq!((walk(&older, false), walk(&older, true)), (vec![Agy, Codex, Claude], vec![Codex, Claude, Agy]));
    }
}
