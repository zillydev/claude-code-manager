//! The `/` menu's keys while it is open (`SlashMenu.tsx` `onKey`): ↑/↓ move the highlight, Enter runs the highlighted
//! row, Tab completes one. A key the menu does not take goes on to the box with the menu still open.

use rune::Key;

use crate::chat::keys::Press;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlashKey {
    /// ↑ (`false`) or ↓ through the ranked rows (`step_row`), kept for this query.
    Step(bool),
    /// Enter on the highlighted row: the box's first word becomes it (`with_command`), the menu closes and the box
    /// submits. `ctrl`: ⌃Enter, which sends now when a turn runs.
    Pick { ctrl: bool },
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
        Key::Enter if !(m.cmd || m.alt || m.shift || m.logo) => {
            Some(if highlighted { SlashKey::Pick { ctrl: m.ctrl } } else { SlashKey::Close })
        }
        Key::Tab if plain => Some(SlashKey::Complete),
        _ => None,
    }
}
