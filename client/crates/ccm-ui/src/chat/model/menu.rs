//! The ⌥P panel's keys and highlight (`menu_key`, `reduce`): ↑/↓ highlight a row (and More), a number, Enter or a click
//! puts the session on that model and closes, ←/→ step its effort, U flips Claude's ultracode, Tab and ⇧Tab show a
//! start screen's next and previous provider, ⌘↵ saves the session's choice as the default for new sessions and closes.
//! What a change writes and sends is `apply`'s.

use rune::{Key, PhysicalKeyCode};

use super::{ModelRow, Shown, visible_count};
use crate::chat::keys::Press;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    /// The highlighted position: a row, or `visible` for More.
    pub active: Option<usize>,
    pub more: bool,
}

impl Menu {
    /// Highlighting the session's row, with every row shown when that one is past the first few.
    pub fn open(rows: &[ModelRow], current: Option<usize>) -> Menu {
        Menu { active: current, more: current.is_some_and(|c| c >= visible_count(rows, false)) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAction {
    /// Taken, nothing changes (a repeat, a number naming no row).
    Swallow,
    /// The panel closes; `handled` false lets the key go on to the box.
    Close {
        handled: bool,
    },
    /// The session takes row `n`'s model; the panel closes.
    Pick(usize),
    Highlight(usize),
    /// ← (`false`) or → on the session's effort.
    Step(bool),
    /// A level pressed on the strip.
    Effort(String),
    More,
    /// U or a press on its row: the session's ultracode flips.
    Ultracode,
    /// F or a press on its row: the session's Codex Fast mode flips.
    Fast,
    /// ⌘↵ or the footer's button: the session's choice becomes the default for new sessions; the panel closes.
    SaveDefault,
    /// Tab (⇧Tab `back`): a start screen's next (previous) provider tab, wrapping; nothing once the session took a prompt.
    Tab {
        back: bool,
    },
}

impl MenuAction {
    /// Whether the key stops here.
    pub fn handled(&self) -> bool {
        !matches!(self, MenuAction::Close { handled: false })
    }
}

/// What a key does to the open panel (U only while `shown` offers ultracode); `None` leaves the key alone and the panel
/// open (an IME, a bare modifier).
pub fn menu_key(p: &Press, menu: &Menu, rows: &[ModelRow], shown: &Shown) -> Option<MenuAction> {
    let m = p.ev.mods;
    if p.composing || matches!(p.ev.key, Key::Modifier { .. }) {
        return None;
    }
    let held = |action: MenuAction| if p.repeat { MenuAction::Swallow } else { action };
    if p.option_letter() == Some('p') {
        return Some(held(MenuAction::Close { handled: true }));
    }
    // Shift may ride along on the arrows and digits and turns Tab back; U takes it bare.
    let plain = !(m.cmd || m.alt || m.ctrl || m.logo);
    let bare = plain && !m.shift;
    if p.ev.key == Key::Tab && plain {
        return Some(held(MenuAction::Tab { back: m.shift }));
    }
    if rows.is_empty() {
        return Some(held(MenuAction::Close { handled: false }));
    }
    let visible = visible_count(rows, menu.more);
    let has_more = visible < rows.len();
    let positions = visible + usize::from(has_more);
    let on_more = has_more && menu.active == Some(visible);
    let on_row = menu.active.filter(|a| *a < visible);
    let command = (m.cmd || m.logo) && !(m.alt || m.ctrl || m.shift);
    Some(match &p.ev.key {
        Key::Text(t) if plain && t.len() == 1 && t.chars().all(|c| c.is_ascii_digit()) => {
            let n = t.parse::<usize>().unwrap_or(0);
            if p.repeat || n == 0 || n > visible.min(9) { MenuAction::Swallow } else { MenuAction::Pick(n - 1) }
        }
        Key::Up | Key::Down if plain => {
            let down = p.ev.key == Key::Down;
            let next = match menu.active {
                None if down => 0,
                None => positions - 1,
                Some(a) if down => (a + 1) % positions,
                Some(a) => (a + positions - 1) % positions,
            };
            MenuAction::Highlight(next)
        }
        Key::Left | Key::Right if plain => held(MenuAction::Step(p.ev.key == Key::Right)),
        Key::Enter if command => held(MenuAction::SaveDefault),
        Key::Enter if !(m.cmd || m.alt || m.shift || m.logo) => match (p.repeat, on_more, on_row) {
            (true, ..) => MenuAction::Swallow,
            (false, true, _) => MenuAction::More,
            (false, false, Some(row)) => MenuAction::Pick(row),
            (false, false, None) => MenuAction::Swallow,
        },
        Key::Text(_) if bare && p.letter_key('u', PhysicalKeyCode::KeyU) && shown.ultracode.is_some() => held(MenuAction::Ultracode),
        Key::Text(_) if bare && p.letter_key('f', PhysicalKeyCode::KeyF) && shown.fast.is_some() => held(MenuAction::Fast),
        _ => MenuAction::Close { handled: false },
    })
}

/// The panel after `action`: only the highlight and More are its own.
pub fn reduce(menu: &Menu, action: &MenuAction) -> Menu {
    let mut next = menu.clone();
    match action {
        MenuAction::Highlight(at) => next.active = Some(*at),
        MenuAction::More => next.more = true,
        _ => {}
    }
    next
}
