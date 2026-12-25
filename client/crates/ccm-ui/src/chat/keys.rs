//! What a key means in the chat pane, layer by layer. A key in the box goes, first match wins: an open menu (`slash`,
//! `model`, then `Held` swallowing the repeats of the key that closed one), the waiting card (`request_key`, then the
//! request lock's `composer_enter`), the queue (`queue_key`), the box itself (`composer_key`), then the pane
//! (`pane_key`). Every layer leaves a key alone while an IME composition is open.

mod dock;
mod pane;
mod sheet;

use ccm_domain::backend::chat::SendMode;
use ccm_domain::machines::request::CardKey;
use rune::{Key, KeyEvent, PhysicalKeyCode};

pub use dock::{CardFocusKey, Held, RowKey, card_focus_key, row_key};
pub use pane::{PaneCtx, PaneKey, pane_key, reaches_box};
pub use sheet::{KEYS_TITLE, pane_keys};

/// Said for ⌥T and ⌥O, which chat cannot honour.
pub const THINKING_LINE: &str = "These models always think: lower the effort instead (⌥P).";
pub const FAST_LINE: &str = "Fast mode works only in the claude CLI: run claude in a terminal and type /fast there.";

/// A key as the chat layers read it: the event, where the key sits (`Tx::physical_key`) and what it types bare
/// (`Tx::key_base`), so ⌥P is P whatever the layout makes it type, whether it is an auto-repeat (`Tx::key_repeat`), and
/// whether the box has an IME composition open (`TextEdit::is_composing`).
#[derive(Clone, Copy, Debug)]
pub struct Press<'a> {
    pub ev: &'a KeyEvent,
    pub code: Option<PhysicalKeyCode>,
    pub base: Option<char>,
    pub repeat: bool,
    pub composing: bool,
}

/// Which key, by position when Rune knows it: what `Held` compares.
#[derive(Clone, Debug, PartialEq)]
pub enum KeyId {
    Code(PhysicalKeyCode),
    Key(Key),
}

impl<'a> Press<'a> {
    /// A key with no physical origin (a script's, a test's) that is not a repeat and not composing.
    pub fn bare(ev: &'a KeyEvent) -> Press<'a> {
        Press { ev, code: None, base: None, repeat: false, composing: false }
    }

    fn no_mods(&self) -> bool {
        let m = self.ev.mods;
        !(m.shift || m.cmd || m.alt || m.ctrl || m.logo)
    }

    /// Only the modifiers named true may be held, and ⌘ never.
    fn only(&self, shift: bool, alt: bool, ctrl: bool) -> bool {
        let m = self.ev.mods;
        !m.cmd && !m.logo && (shift || !m.shift) && (alt || !m.alt) && (ctrl || !m.ctrl)
    }

    fn is(&self, key: &Key) -> bool {
        &self.ev.key == key
    }

    /// The letter the key types under the layout with no modifier, else the typed one: what ⌃C and ⌃J match.
    pub fn letter(&self) -> Option<char> {
        if let Some(base) = self.base
            && matches!(self.ev.key, Key::Text(_) | Key::Command(_))
        {
            return Some(base.to_ascii_lowercase());
        }
        let typed = match &self.ev.key {
            Key::Text(t) => one_char(t),
            Key::Command(c) => Some(*c),
            _ => None,
        };
        typed.map(|c| c.to_ascii_lowercase())
    }

    /// The letter key `letter` (lowercase) in either case (Caps Lock types `U`): by what it types under the layout, and
    /// by position (`code`) where the layout types no Latin letter there (Cyrillic, Greek).
    pub(crate) fn letter_key(&self, letter: char, code: PhysicalKeyCode) -> bool {
        match self.letter() {
            Some(typed) if typed.is_ascii_alphabetic() => typed == letter,
            _ => self.code == Some(code),
        }
    }

    pub fn id(&self) -> KeyId {
        self.code.map_or_else(|| KeyId::Key(self.ev.key.clone()), KeyId::Code)
    }

    /// One character typed with neither ⌘ nor ⌃ (Shift and ⌥ allowed): a key that lands as text.
    fn printable(&self) -> Option<char> {
        let m = self.ev.mods;
        if m.cmd || m.ctrl || m.logo {
            return None;
        }
        match &self.ev.key {
            Key::Text(t) => one_char(t),
            _ => None,
        }
    }

    /// The P, J, T or O key held with ⌥ and neither ⌘ nor ⌃ (Shift allowed): by position,
    /// since ⌥P types `π`; a key with no position (a script's) by its letter.
    fn option_key(&self) -> Option<char> {
        const KEYS: [(PhysicalKeyCode, char); 4] =
            [(PhysicalKeyCode::KeyP, 'p'), (PhysicalKeyCode::KeyJ, 'j'), (PhysicalKeyCode::KeyT, 't'), (PhysicalKeyCode::KeyO, 'o')];
        let m = self.ev.mods;
        if !m.alt || m.cmd || m.ctrl || m.logo {
            return None;
        }
        match self.code {
            Some(code) => KEYS.iter().find(|(k, _)| *k == code).map(|(_, c)| *c),
            None => self.letter().filter(|c| matches!(c, 'p' | 'j' | 't' | 'o')),
        }
    }

    /// ⌥P, ⌥J, ⌥T or ⌥O without Shift: the pane's chords.
    pub(crate) fn option_letter(&self) -> Option<char> {
        self.option_key().filter(|_| !self.ev.mods.shift)
    }

    fn space(&self) -> bool {
        matches!(&self.ev.key, Key::Text(t) if t == " ")
    }

    fn enter(&self) -> bool {
        self.is(&Key::Enter)
    }

    /// Enter with no ⌘, ⌥ or ⇧ (⌃ allowed): the Enter that sends.
    fn plain_enter(&self) -> bool {
        self.enter() && self.only(false, false, true)
    }

    fn ctrl_enter(&self) -> bool {
        let m = self.ev.mods;
        self.enter() && m.ctrl && !m.cmd && !m.alt && !m.shift && !m.logo
    }

    fn cmd_enter(&self) -> bool {
        let m = self.ev.mods;
        self.enter() && (m.cmd || m.logo) && !m.ctrl && !m.alt && !m.shift
    }
}

fn one_char(t: &str) -> Option<char> {
    let mut chars = t.chars();
    chars.next().filter(|_| chars.next().is_none())
}

/// The box's own keys (`composer_key`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxKey {
    Send,
    /// Insert a line break at the selection.
    Newline,
    /// Replace the `\` before the caret with a line break.
    BackslashNewline,
    /// ↑ / ↓ with no modifier: recall (`queue::recall_step`), else the caret moves.
    Up,
    Down,
    /// ⌘Enter and ⌃Enter that no queue rule took: nothing, where Rune would submit.
    Swallow,
}

pub fn composer_key(p: &Press, before_caret: &str) -> Option<BoxKey> {
    if p.composing {
        return None;
    }
    let m = p.ev.mods;
    if p.enter() {
        return Some(match (m.shift, m.cmd || m.logo || m.ctrl, m.alt) {
            (true, _, _) => return None,
            (false, true, _) => BoxKey::Swallow,
            (false, false, true) => BoxKey::Newline,
            (false, false, false) if before_caret.ends_with('\\') => BoxKey::BackslashNewline,
            (false, false, false) => BoxKey::Send,
        });
    }
    if m.ctrl && p.only(true, false, true) && p.letter() == Some('j') {
        return Some(BoxKey::Newline);
    }
    match &p.ev.key {
        Key::Up if p.no_mods() => Some(BoxKey::Up),
        Key::Down if p.no_mods() => Some(BoxKey::Down),
        _ => None,
    }
}

/// The queue's keys in the box (`queue_key`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueKey {
    /// Every queued prompt back into the box, oldest first, before its text.
    TakeBack,
    /// A card waits: it owns the box's text.
    Swallow,
    /// Send the box as the mode says: ⌘Enter queues, ⌃Enter interrupts (idle, either starts a turn).
    Submit(SendMode),
    /// ⌃Enter in an empty box: stop the turn so the oldest queued prompt runs now.
    SendNow,
}

/// What the queue sees: a turn runs (or the host starts), how many prompts wait behind it, a card is up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueueCtx {
    pub running: bool,
    pub queued: usize,
    pub request: bool,
}

pub fn queue_key(p: &Press, box_empty: bool, cx: QueueCtx) -> Option<QueueKey> {
    if p.composing {
        return None;
    }
    if p.is(&Key::Up) && p.no_mods() {
        return (box_empty && cx.queued > 0).then_some(QueueKey::TakeBack);
    }
    let mode = if p.ctrl_enter() {
        SendMode::Interrupt
    } else if p.cmd_enter() {
        SendMode::Queue
    } else {
        return None;
    };
    match (cx.request, box_empty, cx.running) {
        (true, _, _) => Some(QueueKey::Swallow),
        (false, false, _) => Some(QueueKey::Submit(mode)),
        (false, true, true) if mode == SendMode::Interrupt && cx.queued > 0 => Some(QueueKey::SendNow),
        _ => None,
    }
}

/// The box's keys while a card waits (`request_key`); `None` while a menu is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestKey {
    /// To the request lock's `composer_enter`: a blank box is the card's Enter, text is its answer (or deny reason).
    Enter,
    /// An arrow or Space with an empty box moves on the card.
    Card(CardKey),
    /// ⌃Enter or ⌘Enter with text: refused with `card::waiting_line`, never sent past the card.
    Waiting,
}

pub fn request_key(p: &Press, box_text: &str, menu_open: bool) -> Option<RequestKey> {
    if p.composing || menu_open {
        return None;
    }
    let blank = box_text.trim().is_empty();
    if p.ctrl_enter() || p.cmd_enter() {
        return (!blank).then_some(RequestKey::Waiting);
    }
    if p.plain_enter() {
        return Some(RequestKey::Enter);
    }
    if !blank || !p.no_mods() {
        return None;
    }
    let key = match &p.ev.key {
        Key::Up => CardKey::Up,
        Key::Down => CardKey::Down,
        Key::Left => CardKey::Left,
        Key::Right => CardKey::Right,
        Key::Text(t) if t == " " => CardKey::Space,
        _ => return None,
    };
    Some(RequestKey::Card(key))
}

#[cfg(test)]
mod tests;
