//! The ⌥P panel over the chip (⌥P, the chip, `/model`, `/effort`): every change is the shown session's at once (its
//! pick stored and told to its host, which core keeps for the next start while none runs), ⌘↵ saves the session's
//! choice and provider as the default for new sessions, and on a start screen Tab (⇧Tab) shows the next (previous)
//! provider's tab, whose choice is stored apart (`start_key`) until the first send.

use ccm_domain::Provider;
use ccm_domain::backend::chat::{ChatInfo, ModelChoice};
use ccm_domain::backend::composer::{ComposerCommand, Pick, default_key};

use crate::chat::keys::Press;
use crate::chat::model::{
    self, Change, Menu, MenuAction, ModelRow, Shown, current_row, default_text, live, menu_key, menu_rows, reduce, saved,
};
use crate::state::State;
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
    pub(in crate::state) fn ran_pick(&self) -> Option<Pick> {
        if self.start_tab().is_some() {
            return None;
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
                model::shown(provider, hosted.map(|c| &c.settings), doc.pick_for(&key, provider, ran.as_ref()))
            }
        };
        // Codex's configured thread model can differ from model/list's default. Replay picks with the model offering the level.
        if provider == Provider::Codex && shown.model.is_none() {
            shown.model.clone_from(&default_model);
        }
        Shown { default_model, ..shown }.normalized(provider, self.chat_models()).with_model_defaults(provider, self.chat_models())
    }

    /// The row ticked as the shown session's model.
    pub fn model_ticked(&self, rows: &[ModelRow], shown: &Shown) -> Option<usize> {
        current_row(rows, shown.model.as_deref(), shown.default_model.as_deref())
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
        let (rows, shown) = self.model_rows();
        let current = self.model_ticked(&rows, &shown);
        self.chat.slash = None;
        self.chat.tasks = None;
        self.chat.stash = None;
        self.chat.model = Some(Menu::open(&rows, current));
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

    /// A key while the panel is open; false when it goes on to the box.
    pub(super) fn model_press(&mut self, p: &Press) -> bool {
        let Some(menu) = self.chat.model.clone() else { return false };
        let (rows, shown) = self.model_rows();
        let Some(action) = menu_key(p, &menu, &rows, &shown) else { return false };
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
            MenuAction::Tab { back } => {
                if let Some(tab) = self.start_tab() {
                    self.model_tab(next_tab(tab, back));
                }
            }
            other @ (MenuAction::Swallow | MenuAction::Highlight(_) | MenuAction::More) => {
                self.chat.model = Some(reduce(&menu, &other));
            }
        }
    }

    /// A start screen's panel shows `provider`'s tab, on its row; the draft stays as it is.
    pub fn model_tab(&mut self, provider: Provider) {
        self.show_start_tab(provider);
        if self.chat.model.is_some() {
            self.open_model_menu();
        }
    }

    /// `change` made to the shown session: its pick stored (a start screen's under its tab, sent at the first send),
    /// and the session's host told, or core, which keeps it for the next start while no host runs.
    fn change_model(&mut self, change: &Change) {
        let Some(key) = self.pick_key() else { return };
        let (rows, shown) = self.model_rows();
        let ticked = self.model_ticked(&rows, &shown);
        let Some(made) = live(change, &rows, ticked, &shown, self.shared.now_ms()) else { return };
        self.shared.compose(ComposerCommand::SetPick { key, pick: Some(made.pick.clone()) });
        let Some(id) = self.active.clone().filter(|_| self.start_tab().is_none()) else { return };
        if self.chat().is_some_and(|c| c.hosted()) {
            self.shared.chosen(&id, made.pick);
        }
        made.commands.into_iter().for_each(|command| self.send_chat(command));
    }

    /// ⌘↵: new sessions start on the shown session's provider, model, effort and ultracode.
    fn save_model_default(&mut self) {
        let Some(provider) = self.chat_provider() else { return };
        let (rows, shown) = self.model_rows();
        let pick = saved(&rows, self.model_ticked(&rows, &shown), &shown, self.shared.now_ms());
        self.shared.compose(ComposerCommand::SetPick { key: default_key(provider), pick: Some(pick) });
        if provider != self.config().ui.default_new_provider {
            self.save_settings(|c| c.ui.default_new_provider = provider);
        }
    }
}

/// The start screen's tab after `provider` (before it when `back`), in `Provider::ALL`'s order, wrapping.
fn next_tab(provider: Provider, back: bool) -> Provider {
    let all = Provider::ALL;
    let at = all.iter().position(|p| *p == provider).unwrap_or(0);
    let step = if back { all.len() - 1 } else { 1 };
    all[(at + step) % all.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_and_shift_tab_walk_the_three_tabs_wrapping() {
        let forward: Vec<Provider> = Provider::ALL.iter().map(|p| next_tab(*p, false)).collect();
        assert_eq!(forward, [Provider::Agy, Provider::Codex, Provider::Claude]);
        let back: Vec<Provider> = Provider::ALL.iter().map(|p| next_tab(*p, true)).collect();
        assert_eq!(back, [Provider::Codex, Provider::Claude, Provider::Agy]);
    }
}
