//! The highlighted row of the waiting card, of an open menu and of the tasks panel stays in view as the keys move it, by the least scroll
//! that shows it: a key that moves one scrolls it into its own scroller.

use ccm_domain::backend::request::RequestBody;
use rune::Tx;

use super::keys::CARD;
use crate::chat::model::visible_count;
use crate::state::State;

/// The `/` menu's surface key.
pub const SLASH_MENU: &str = "slash-menu";
/// The model menu's surface key.
pub const MODEL_MENU: &str = "model-menu";
/// The model menu's "More models" row.
pub const MODEL_MORE: &str = "model-more";
/// The background tasks' panel's surface key.
pub const TASKS_PANEL: &str = "tasks-panel";
/// The Prompt Stash popover's surface key.
pub const STASH_POPOVER: &str = "stash-popover";

/// The stash popover's row for entry `id`.
pub fn stash_row(id: &str) -> String {
    format!("stash-row:{id}")
}

/// The tasks panel's row for task `id`.
pub fn task_row(id: &str) -> String {
    format!("task-row:{id}")
}

/// The card's option row `i` (a permission's options, a question part's choices).
pub fn card_option(i: usize) -> String {
    format!("card-option-{i}")
}

/// The question part's own-answer row.
pub const CARD_OWN: &str = "card-own";

/// The `/` menu's row for command `name`.
pub fn slash_row(name: &str) -> String {
    format!("slash:{name}")
}

/// The model menu's row `i`.
pub fn model_row(i: usize) -> String {
    format!("model-row-{i}")
}

/// Each highlighted row on screen, with the surface whose scroller holds it.
pub(super) type Highlights = Vec<(&'static str, String)>;

impl State {
    pub(super) fn highlights(&self) -> Highlights {
        let mut out = Highlights::new();
        // The live fold, not this frame's copy: a card key steps the app-wide lock at once.
        let live = self.active.as_ref().and_then(|id| self.shared.chat_now(id));
        if let Some((card, s)) = live.as_ref().and_then(|c| c.lock.head()) {
            let own = match &card.body {
                RequestBody::Questions { questions } => questions.get(s.part).is_some_and(|q| s.highlight >= q.options.len()),
                RequestBody::Permission(_) => false,
            };
            out.push((CARD, if own { CARD_OWN.to_owned() } else { card_option(s.highlight) }));
        }
        if self.chat.slash.is_some()
            && let Some(name) = self.slash_ranked().1
        {
            out.push((SLASH_MENU, slash_row(&name)));
        }
        if let Some(active) = self.chat.model.as_ref().and_then(|m| m.active.map(|a| (a, m.more))) {
            let visible = visible_count(&self.model_rows().0, active.1);
            out.push((MODEL_MENU, if active.0 >= visible { MODEL_MORE.to_owned() } else { model_row(active.0) }));
        }
        if let Some(id) = self.chat.tasks.as_ref().and_then(|t| t.panel.active()) {
            out.push((TASKS_PANEL, task_row(id)));
        }
        if let Some(id) = self.chat.stash.as_ref().and_then(|p| p.active()) {
            out.push((STASH_POPOVER, stash_row(id)));
        }
        out
    }

    /// Scrolls each row the key just highlighted into view in its surface.
    pub(super) fn reveal_moved(&self, before: &Highlights, tx: &mut Tx) {
        for (scope, key) in self.highlights() {
            if !before.iter().any(|(s, k)| *s == scope && *k == key) {
                tx.scroll_into_view_in(scope, key);
            }
        }
    }
}
