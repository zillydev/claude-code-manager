//! The dock's other stops, for the views to bind: the waiting card (a row's press, a number, its Answer or Deny button
//! with the box's text, its keys once Shift+Tab focused it) and the queue tray's rows (Edit, Withdraw, Send now and
//! their keys). Every card input goes through the app-wide request lock, so a second one meets the answer in flight.

use ccm_domain::backend::chat::{ChatCommand, PromptId, SendMode};
use ccm_domain::backend::request::{RequestAnswer, RequestCard};
use ccm_domain::machines::focus::escape::KeyFocus;
use ccm_domain::machines::queue::ComposerTurn;
use ccm_domain::machines::request::{CardKey, LockInput, ask_prompt};
use rune::{KeyEvent, Tx};

use super::keys::queue_row;
use crate::chat::keys::{CardFocusKey, Press, RowKey, card_focus_key, row_key};
use crate::state::State;

impl State {
    /// One input on the shown session's head card; false when the card did not take it.
    pub(super) fn card_input(&mut self, input: LockInput) -> bool {
        let Some(session) = self.active.clone().filter(|_| self.reaches_active()) else { return false };
        let step = self.shared.lock_input(&session, &self.key, input);
        let handled = step.handled;
        self.lock_effects(step);
        handled
    }

    /// A press on the card's row `row` (0 is the first).
    pub fn card_click(&mut self, row: usize) -> bool {
        let at_ms = self.now_at();
        self.card_input(LockInput::Click { row, at_ms })
    }

    /// A number on the focused card (1 is the first row); `repeat`: a held key's auto-repeat.
    pub fn card_digit(&mut self, n: u32, repeat: bool) -> bool {
        let at_ms = self.now_at();
        self.card_input(LockInput::Digit { n, repeat, at_ms })
    }

    /// An arrow, Space or Enter on the focused card.
    pub fn card_key(&mut self, key: CardKey, repeat: bool) -> bool {
        let at_ms = self.now_at();
        self.card_input(LockInput::Key { key, repeat, at_ms })
    }

    /// The card's Answer or Deny button: the box's text goes to the card.
    pub fn card_submit(&mut self) -> bool {
        let (text, at_ms) = (self.chat.draft.text.clone(), self.now_at());
        self.card_input(LockInput::Submit { text, at_ms })
    }

    /// The card's answer to the questions Codex left open, as the prompt it takes for one: it steers the running turn or
    /// starts the next. Words from the box leave as any prompt does, their images with them; one that cannot go leaves the
    /// card and the box as they were.
    pub(super) fn answer_ask(&mut self, card: &RequestCard, answer: &RequestAnswer) {
        let Some(session) = self.active.clone() else { return };
        let boxed = self.chat.draft.text.trim().to_owned();
        let sent = ask_prompt(card, answer).and_then(|says| {
            if says == boxed {
                return self.submit_as(SendMode::Steer, false);
            }
            if !self.reaches_active() || self.starts_in_archived(SendMode::Steer) {
                return None;
            }
            let RequestAnswer::Answers { answers } = answer else { return None };
            let from_box = !boxed.is_empty() && answers.iter().any(|(_, a)| a.typed.as_ref() == Some(&boxed));
            Some(if from_box { self.send_box(says, SendMode::Steer) } else { self.send_prompt(says, Vec::new(), SendMode::Steer) })
        });
        if sent.is_none() {
            self.shared.ask_unsent(&session);
        }
    }

    /// The card's ✕: the question on screen goes unanswered, and Codex hears nothing.
    pub fn dismiss_ask(&mut self) {
        if let Some(session) = self.active.clone() {
            self.shared.dismiss_ask(&session);
        }
    }

    /// A key on the card once Shift+Tab focused it; `on_control`: focus sits on a control inside it. A row it
    /// highlights scrolls into view.
    pub fn card_press(&mut self, ev: &KeyEvent, on_control: bool, tx: &mut Tx) -> bool {
        let before = self.highlights();
        let handled = self.card_route(ev, on_control, tx);
        self.reveal_moved(&before, tx);
        handled
    }

    fn card_route(&mut self, ev: &KeyEvent, on_control: bool, tx: &mut Tx) -> bool {
        let p = Press { ev, code: tx.physical_key(), base: tx.key_base(), repeat: tx.key_repeat(), composing: false };
        match card_focus_key(&p, on_control) {
            Some(CardFocusKey::Back) => {
                self.chat.draft.focused = true;
                true
            }
            Some(CardFocusKey::Card(key)) => self.card_key(key, p.repeat),
            Some(CardFocusKey::Digit(n)) => self.card_digit(n, p.repeat),
            Some(CardFocusKey::Box) => self.type_into_box(ev),
            None => false,
        }
    }

    /// A printable key that belongs in the box: the box takes focus and the character.
    pub(super) fn type_into_box(&mut self, ev: &KeyEvent) -> bool {
        self.chat.draft.focused = true;
        if let rune::Key::Text(t) = &ev.key {
            self.chat.draft.insert(t);
            self.box_edited();
            self.slash_follow();
        }
        true
    }

    /// A queue row's Edit: the prompt comes back into the box, ahead of its text, and the box takes focus.
    pub fn queue_edit(&mut self, prompt: PromptId) {
        let Some(session) = self.active.clone() else { return };
        if self.shared.take_back(&session, &self.key, &prompt, false) {
            self.chat.draft.focused = true;
        }
    }

    /// A queue row's Withdraw: the prompt comes back out of the queue for ↑ recall, not into the box.
    pub fn queue_withdraw(&mut self, prompt: PromptId) {
        let Some(session) = self.active.clone() else { return };
        self.shared.take_back(&session, &self.key, &prompt, true);
    }

    pub(crate) fn can_interrupt_for_queue(&self) -> bool {
        self.composer_turn() == ComposerTurn::Foreground
            && self.chat().is_some_and(|c| c.lock.may_close_idle())
            && self.archived_here().is_none()
    }

    /// The first queue row's Send now stops the foreground reply so the queue runs.
    pub fn queue_send_now(&mut self) {
        if self.can_interrupt_for_queue() {
            self.send_chat(ChatCommand::SendNow);
        }
    }

    /// A key on `prompt`'s queue row while it has focus: ↑/↓ move to the row before or after it, and after a Withdraw
    /// focus goes to the row after it (or the box), by prompt, so it lands where it was meant to as rows leave.
    pub fn queue_row_press(&mut self, prompt: &PromptId, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let p = Press { ev, code: tx.physical_key(), base: tx.key_base(), repeat: tx.key_repeat(), composing: false };
        let rows: Vec<PromptId> = self.chat().map(|c| c.queued().map(|p| p.prompt.clone()).collect()).unwrap_or_default();
        let request = self.chat().is_some_and(|c| c.lock.head().is_some());
        let Some(at) = rows.iter().position(|r| r == prompt) else { return false };
        let (before, after) = (at.checked_sub(1).and_then(|b| rows.get(b)), rows.get(at + 1));
        match row_key(&p, request) {
            Some(RowKey::Previous) => tx.focus(queue_row(before.unwrap_or(prompt)), true),
            Some(RowKey::Next) => {
                if let Some(after) = after {
                    tx.focus(queue_row(after), true);
                }
            }
            Some(RowKey::Toggle) => self.toggle_queued(prompt),
            Some(RowKey::Swallow) => {}
            Some(RowKey::Edit | RowKey::Withdraw) if !self.may_take_back(prompt) => {}
            Some(RowKey::Edit) => self.queue_edit(prompt.clone()),
            Some(RowKey::Withdraw) => {
                self.queue_withdraw(prompt.clone());
                match after {
                    Some(after) => tx.focus(queue_row(after), true),
                    None => self.chat.draft.focused = true,
                }
            }
            Some(RowKey::SendNow) => self.queue_send_now(),
            Some(RowKey::Box) => return self.type_into_box(ev),
            None => return false,
        }
        true
    }

    /// `prompt` is the host's to give back (a row still sending is not yet the CLI's queue's) and no window asked for
    /// it, as this window last drew the fold; the ask itself is claimed against the fold as it is now.
    fn may_take_back(&self, prompt: &PromptId) -> bool {
        self.chat().is_some_and(|c| c.withdrawable().contains(prompt))
    }

    /// A press on a queued row's text (or its key): it opens to its whole text, or clamps again.
    pub fn toggle_queued(&mut self, prompt: &PromptId) {
        match self.chat.queue_open.iter().position(|p| p == prompt) {
            Some(at) => drop(self.chat.queue_open.remove(at)),
            None => self.chat.queue_open.push(prompt.clone()),
        }
    }

    /// The card took the keys, or gave them up: its keys line says which keys it takes.
    pub fn card_focus_moved(&mut self, focused: bool) {
        self.chat.card_focused = focused;
        self.focus_moved(KeyFocus::Dock, focused);
    }
}
