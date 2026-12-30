//! Keys in the box (`on_input_key`), first match wins: an open menu (model, then `/`, then the held key that closed
//! one), the waiting card and its flight (`Shared::composer_enter`), the queue, the box's own keys. The pane's
//! keys (Esc and the stop chords, ⌥P, ⌘/, paging, Shift+Tab, typing or ↑ from the transcript) go through the window's
//! router (`state::keys`), which sees every key first; a ⌘V no field took reaches the root's paste handler here.

use ccm_domain::backend::chat::PromptId;
use ccm_domain::backend::request::RequestSource;
use ccm_domain::machines::focus::escape::{EscAction, KeyFocus, StopChord, stop_chord};
use ccm_domain::machines::queue::{ComposerTurn, Direction};
use ccm_domain::machines::request::{ComposerEnter, LockEffect, LockInput, LockStep};
use rune::{ClipboardContent, KeyEvent, Tx};

use super::Line;
use crate::chat::card::waiting_line;
use crate::chat::keys::{
    BoxKey, FAST_LINE, PaneCtx, PaneKey, Press, QueueCtx, QueueKey, RequestKey, THINKING_LINE, composer_key, pane_key, queue_key,
    reaches_box, request_key,
};
use crate::state::State;
use crate::state::transcript::SCROLL;

/// The key `ev` as the chat layers read it, with what Rune says of where it sits and whether it repeats.
fn press<'a>(s: &State, ev: &'a KeyEvent, tx: &Tx) -> Press<'a> {
    Press { ev, code: tx.physical_key(), base: tx.key_base(), repeat: tx.key_repeat(), composing: s.chat.draft.is_composing() }
}

/// The box's `on_input_key`: true when the key was the chat's. A row it highlights scrolls into view.
pub fn on_composer_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let before = s.highlights();
    let handled = composer_key_route(s, ev, tx);
    s.reveal_moved(&before, tx);
    handled
}

fn composer_key_route(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let p = press(s, ev, tx);
    if p.composing {
        return false;
    }
    if s.chat.model.is_some() {
        return s.model_press(&p);
    }
    if s.chat.stash.is_some() && s.stash_press(&p) {
        return true;
    }
    if s.chat.tasks.is_some() && s.tasks_press(&p) {
        return true;
    }
    if s.chat.slash.is_some() && s.slash_press(&p) {
        return true;
    }
    if s.chat.held.swallows(&p) {
        return true;
    }
    if let Some(handled) = s.request_press(&p) {
        return handled;
    }
    if let Some(handled) = s.queue_press(&p) {
        return handled;
    }
    s.box_press(&p)
}

/// The box's `on_input_paste`: an open model menu's search line takes text; an image (or image files) attach; other text
/// pastes as usual.
pub fn on_composer_paste(s: &mut State, content: &ClipboardContent, _tx: &mut Tx) -> bool {
    s.model_paste(content.text()) || s.attach_pasted(content)
}

/// The root's `on_paste_content`: ⌘V (or Edit ▸ Paste) with no field focused, from where a typed letter would reach the
/// box, pastes into the box and gives it the caret. Rune asks an open modal's handler instead of this one.
pub fn on_window_paste(s: &mut State, content: &ClipboardContent, tx: &mut Tx) {
    if s.chat_provider().is_none() || !(s.chat.card_focused || reaches_box(s.key_focus(tx))) {
        return;
    }
    s.chat.draft.focused = true;
    if s.attach_pasted(content) || content.text().is_empty() {
        return;
    }
    s.chat.draft.paste(content.text());
    s.composer_changed();
}

impl State {
    /// A pasted image, or image files, attach; false when the clipboard held neither.
    fn attach_pasted(&mut self, content: &ClipboardContent) -> bool {
        if let Some(image) = content.image() {
            self.attach(None, image.png());
            return true;
        }
        let files: Vec<_> = content.files().iter().filter(|p| crate::chat::attach::is_image_path(p)).cloned().collect();
        if files.is_empty() {
            return false;
        }
        self.attach_files(files);
        true
    }

    /// The waiting card's layer: `None` passes the key on.
    fn request_press(&mut self, p: &Press) -> Option<bool> {
        let session = self.active.clone()?;
        let chat = self.shared.chat_now(&session);
        let parked = chat.as_ref().is_some_and(|c| !c.lock.may_close_idle());
        let waiting = parked || chat.as_ref().is_some_and(|c| c.card().is_some());
        let menu = self.chat.slash.is_some() || self.chat.model.is_some() || self.chat.stash.is_some();
        match request_key(p, &self.chat.draft.text, menu)? {
            // A card's answer cannot reach an unreachable machine; Enter waits rather than strand it in flight.
            RequestKey::Enter if waiting && !self.reaches_active() => Some(true),
            // An image alone is a prompt, and a prompt answers a question Codex left open.
            RequestKey::Enter if !parked && self.chat.draft.text.trim().is_empty() && self.box_has_content() => None,
            RequestKey::Enter => match self.shared.composer_enter(&session, &self.key, &self.chat.draft.text, p.repeat) {
                ComposerEnter::Prompt => None,
                ComposerEnter::Swallowed => Some(true),
                ComposerEnter::Card(step) => {
                    self.lock_effects(step);
                    Some(true)
                }
            },
            RequestKey::Card(key) if waiting => Some(self.card_input(LockInput::Key { key, repeat: p.repeat, at_ms: self.now_at() })),
            RequestKey::Waiting if parked => {
                let card = chat.as_ref().and_then(|c| c.lock.head().map(|(card, s)| waiting_line(card, s)));
                self.chat.line = card.map(|text| Line { text, send_anyway: false });
                Some(true)
            }
            RequestKey::Card(_) | RequestKey::Waiting => None,
        }
    }

    /// The backend's clock as the request lock reads it.
    pub(crate) fn now_at(&self) -> u64 {
        self.shared.now_ms().max(0).unsigned_abs()
    }

    /// What a card input left for the box: a line, or its text taken into the card.
    pub(super) fn lock_effects(&mut self, step: LockStep) {
        for effect in step.effects {
            match effect {
                LockEffect::Answer { card, answer } if card.source == RequestSource::CodexAsk => self.answer_ask(&card, &answer),
                LockEffect::Refuse(text) => self.chat.line = Some(Line { text, send_anyway: false }),
                LockEffect::ClearBox => {
                    self.set_box(String::new());
                    self.store_draft();
                }
                LockEffect::Answer { .. } | LockEffect::ClearBoxIf(_) | LockEffect::ReturnToComposer(_) => {}
            }
        }
        // The input may have moved the card to or past a secret part.
        self.sync_secret_box();
    }

    /// The queue's layer: take-back on ↑, ⌘Enter's queue, ⌃Enter's interrupt and, in an empty box, its Send now.
    fn queue_press(&mut self, p: &Press) -> Option<bool> {
        let chat = self.chat();
        let cx = QueueCtx {
            running: self.composer_turn() == ComposerTurn::Foreground,
            queued: chat.map_or(0, |c| c.withdrawable().len()),
            request: chat.is_some_and(|c| !c.lock.may_close_idle()),
        };
        match queue_key(p, !self.box_has_content(), cx)? {
            QueueKey::TakeBack => Some(self.take_back()),
            QueueKey::Swallow => Some(true),
            QueueKey::Submit(mode) => {
                self.submit_as(mode, false);
                Some(true)
            }
            QueueKey::SendNow => {
                self.queue_send_now();
                Some(true)
            }
        }
    }

    /// The box's own keys.
    fn box_press(&mut self, p: &Press) -> bool {
        let caret = self.chat.draft.range().0;
        let before = self.chat.draft.text.get(..caret).unwrap_or_default();
        match composer_key(p, before) {
            Some(BoxKey::Send) => {
                self.submit(false);
                true
            }
            Some(BoxKey::Newline) => {
                self.newline();
                true
            }
            Some(BoxKey::BackslashNewline) => {
                self.backslash_newline();
                true
            }
            Some(BoxKey::Up) => self.recall(Direction::Up),
            Some(BoxKey::Down) => self.recall(Direction::Down),
            Some(BoxKey::Swallow) => true,
            None => false,
        }
    }

    /// The pane's keys, from the window's router before any field sees them: Esc and the stop chords are the router's.
    /// `None` passes the key on.
    pub(in crate::state) fn pane_press(&mut self, ev: &KeyEvent, tx: &mut Tx) -> Option<bool> {
        self.chat_provider()?;
        // A dialog over the pane owns the keyboard.
        if self.overlays.layers().iter().any(|l| !l.surface.is_menu()) {
            return None;
        }
        // The sheet takes every key but its own ⌘/ and ⌘. (Esc is the router's): nothing acts beneath it.
        if self.chat.keys_open {
            match &ev.key {
                rune::Key::Command('/') => {}
                rune::Key::Command('.') => return None,
                _ => return Some(true),
            }
        }
        let p = press(self, ev, tx);
        let chat = self.chat();
        let cx = PaneCtx {
            focus: self.key_focus(tx),
            control: tx.focused().is_some() && self.focus != KeyFocus::Composer,
            request: chat.is_some_and(|c| c.card().is_some()),
            queued: chat.is_some_and(|c| c.queued().next().is_some()),
            menu: self.chat.model.is_some() || self.chat.slash.is_some() || self.chat.tasks.is_some() || self.chat.stash.is_some(),
        };
        let key = pane_key(&p, cx)?;
        // An open model menu hears its own keys first: any other pane key closes it, then acts.
        if !matches!(key, PaneKey::ModelMenu | PaneKey::Swallow | PaneKey::Escape | PaneKey::Stop(_)) {
            self.close_model_menu();
        }
        if !matches!(key, PaneKey::TasksPanel | PaneKey::Swallow | PaneKey::Escape | PaneKey::Stop(_) | PaneKey::FocusComposer) {
            self.close_tasks();
        }
        if !matches!(key, PaneKey::Stash | PaneKey::Swallow | PaneKey::Escape | PaneKey::Stop(_) | PaneKey::FocusComposer) {
            self.close_stash();
        }
        match key {
            PaneKey::Stop(StopChord::CtrlC) => match stop_chord(StopChord::CtrlC, &self.esc_snapshot_at(tx)) {
                EscAction::Nothing => None,
                action => Some(self.take(action, tx)),
            },
            PaneKey::Escape | PaneKey::Stop(_) => None,
            PaneKey::KeysList => {
                self.chat.keys_open = !self.chat.keys_open;
                Some(true)
            }
            PaneKey::TasksPanel => {
                self.toggle_tasks();
                Some(true)
            }
            PaneKey::Stash => Some(self.on_stash_shortcut()),
            PaneKey::ModelMenu => {
                // As the chip does: the box takes focus, so the menu's keys (a number, ↑/↓) reach the menu.
                if !self.close_model_menu() {
                    self.chat.draft.focused = true;
                    self.open_model_menu();
                }
                Some(true)
            }
            key @ (PaneKey::Thinking | PaneKey::Fast) => {
                let text = if key == PaneKey::Thinking { THINKING_LINE } else { FAST_LINE };
                self.chat.line = Some(Line { text: text.to_owned(), send_anyway: false });
                Some(true)
            }
            PaneKey::Swallow => Some(true),
            key @ (PaneKey::PageUp | PaneKey::PageDown) => {
                tx.scroll_page(SCROLL, if key == PaneKey::PageUp { -1 } else { 1 });
                Some(true)
            }
            PaneKey::FocusRequest => {
                tx.focus(CARD, true);
                Some(true)
            }
            PaneKey::FocusQueue => {
                if let Some(newest) = self.chat().and_then(|c| c.queued().last().map(|p| p.prompt.clone())) {
                    tx.focus(queue_row(&newest), true);
                }
                Some(true)
            }
            PaneKey::FocusComposer => Some(self.type_into_box(ev)),
            PaneKey::Recall => self.recall_into_box(&p),
        }
    }

    /// ↑ from the transcript as the box takes it past its menus and card (`pane_key` passes neither); the box takes focus
    /// only when it acted, else the key goes on.
    fn recall_into_box(&mut self, p: &Press) -> Option<bool> {
        let took = self.queue_press(p).unwrap_or_else(|| self.box_press(p));
        self.chat.draft.focused |= took;
        took.then_some(true)
    }
}

/// The focus stop Shift+Tab moves to from the box with a card up.
pub const CARD: &str = "chat-card";

/// The dock's column: a button focused inside it is the dock's (⌃C stops from it, Enter presses it).
pub const DOCK: &str = "dock";

/// A queued prompt's row's focus key, by the prompt, so focus stays on it while rows before it leave; Shift+Tab from the
/// box lands on the newest, as native reverse traversal.
pub fn queue_row(prompt: &PromptId) -> String {
    format!("queue-row-{}", prompt.0)
}
