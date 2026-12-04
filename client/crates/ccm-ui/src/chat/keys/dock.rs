//! Keys on the dock's other stops: a focused queue row (`rowKey`), a card Shift+Tab focused (`focusedCardKey`), and
//! the held key that closed the dock's menu (`dockMenu.held`).

use ccm_domain::machines::request::CardKey;
use rune::Key;

use super::{KeyId, Press, one_char};

/// A focused queue row's keys (`rowKey`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKey {
    Previous,
    Next,
    /// Back into the box, then focus it.
    Edit,
    /// Back out of the queue, kept for ↑ recall; focus the next row, else the box.
    Withdraw,
    /// Show the whole text, or clamp it again.
    Toggle,
    SendNow,
    Swallow,
    /// Focus the box so the character lands there.
    Box,
}

pub fn row_key(p: &Press, request: bool) -> Option<RowKey> {
    if p.composing {
        return None;
    }
    if p.ctrl_enter() {
        return Some(if request { RowKey::Swallow } else { RowKey::SendNow });
    }
    if p.no_mods() {
        let key = match &p.ev.key {
            Key::Up => Some(RowKey::Previous),
            Key::Down => Some(RowKey::Next),
            Key::Enter => Some(RowKey::Edit),
            Key::Backspace | Key::Delete => Some(RowKey::Withdraw),
            Key::Text(t) if t == " " => Some(RowKey::Toggle),
            _ => None,
        };
        if key.is_some() {
            return key;
        }
    }
    (p.printable().is_some_and(|c| c != ' ') && p.option_key().is_none()).then_some(RowKey::Box)
}

/// A card's keys once Shift+Tab focused it (`focusedCardKey`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardFocusKey {
    /// Tab: back to the box.
    Back,
    Card(CardKey),
    Digit(u32),
    /// Focus the box so the character lands there.
    Box,
}

/// `None` leaves the key to the pane (Esc, ⌘., ⌃C stop; ⌥P opens the menu). `on_control`: focus is on a control inside
/// the card (a chevron, a body's toggle), whose own Enter and Space must not answer.
pub fn card_focus_key(p: &Press, on_control: bool) -> Option<CardFocusKey> {
    if p.composing {
        return None;
    }
    if p.is(&Key::Tab) {
        return Some(CardFocusKey::Back);
    }
    if on_control && (p.enter() || p.space()) {
        return None;
    }
    if p.no_mods() {
        let key = match &p.ev.key {
            Key::Up => CardKey::Up,
            Key::Down => CardKey::Down,
            Key::Left => CardKey::Left,
            Key::Right => CardKey::Right,
            Key::Enter => CardKey::Enter,
            Key::Text(t) if t == " " => CardKey::Space,
            Key::Text(t) => match one_char(t).and_then(|c| c.to_digit(10)).filter(|d| *d >= 1) {
                Some(d) => return Some(CardFocusKey::Digit(d)),
                None => return Some(CardFocusKey::Box),
            },
            _ => return None,
        };
        return Some(CardFocusKey::Card(key));
    }
    if p.option_key().is_some() {
        return None;
    }
    p.printable().map(|_| CardFocusKey::Box)
}

/// The key that closed the dock's menu, so its held repeats do nothing once the menu is gone (`dockMenu.held`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Held(Option<KeyId>);

impl Held {
    /// The menu closed on `p`.
    pub fn hold(&mut self, p: &Press) {
        self.0 = Some(p.id());
    }

    pub fn clear(&mut self) {
        self.0 = None;
    }

    /// Whether `p` is a repeat of the held key; any fresh press lets the hold go.
    pub fn swallows(&mut self, p: &Press) -> bool {
        if !p.repeat {
            self.0 = None;
            return false;
        }
        self.0.as_ref() == Some(&p.id())
    }
}
