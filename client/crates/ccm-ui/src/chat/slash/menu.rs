//! The `/` menu's keys while it is open (`slash_key`): ↑/↓ move the highlight, Enter runs the highlighted row, Tab
//! completes one. A key the menu does not take goes on to the box with the menu still open.

use ccm_domain::backend::chat::SendMode;
use rune::Key;

use crate::chat::keys::Press;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlashKey {
    /// ↑ (`false`) or ↓ through the ranked rows (`step_row`), kept for this query.
    Step(bool),
    /// Enter on the highlighted row: the box's first word becomes it (`with_command`), the menu closes and the box
    /// submits in this mode: Enter steers, ⌘Enter queues and ⌃Enter interrupts when a turn runs.
    Pick(SendMode),
    /// Tab: `complete` with the highlighted row, else the first ranked; the menu closes.
    Complete,
    /// The menu closes and the key goes on to the box: the caret left the command word, or Enter found nothing
    /// highlighted, so the text goes as typed.
    Close,
}

/// What `p` does to the open menu. `in_word`: `menu_query` finds the caret in the command word; `highlighted`:
/// `active_row` names a row.
pub fn slash_key(p: &Press, in_word: bool, highlighted: bool) -> Option<SlashKey> {
    if p.composing {
        return None;
    }
    if !in_word {
        return Some(SlashKey::Close);
    }
    let m = p.ev.mods;
    let plain = !(m.cmd || m.ctrl || m.alt || m.shift || m.logo);
    match &p.ev.key {
        Key::Up | Key::Down if plain => Some(SlashKey::Step(p.ev.key == Key::Down)),
        Key::Enter if !(m.alt || m.shift || (m.ctrl && (m.cmd || m.logo))) => {
            let mode = if m.ctrl {
                SendMode::Interrupt
            } else if m.cmd || m.logo {
                SendMode::Queue
            } else {
                SendMode::Steer
            };
            Some(if highlighted { SlashKey::Pick(mode) } else { SlashKey::Close })
        }
        Key::Tab if plain => Some(SlashKey::Complete),
        _ => None,
    }
}
