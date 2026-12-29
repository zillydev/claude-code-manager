//! The ⌥P panel's keys and highlight (`menu_key`, `reduce`): ↑/↓ highlight a row (and More), a number, Enter or a click
//! puts the session on that model and closes, ←/→ step its effort, U flips Claude's ultracode, Tab and ⇧Tab show a
//! start screen's next and previous provider, ⌘↵ saves the session's choice as the default for new sessions and closes.
//! Over a list by vendor every key a text field takes is its search line's, and while that narrows the list ←/→ and ⌘↵
//! hold still, as what they change is hidden. What a change writes and sends is `apply`'s.

use rune::{Key, PhysicalKeyCode};

use super::search::{Erase, erased, finds, typed};
use super::{ModelRow, Shown, searched, visible_count};
use crate::chat::keys::Press;

/// What ↑/↓ lit, by name, as the list can change under the open panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lit {
    /// The row that stores this id (`ModelRow::value`).
    Model(String),
    More,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Menu {
    /// None until a key moves it: the session's row is lit, or a search's first match.
    pub moved: Option<Lit>,
    pub more: bool,
    /// What the search line holds; empty, the whole list shows.
    pub query: String,
    /// ⌘A marked all of `query`: what comes next takes its place.
    pub marked: bool,
}

impl Menu {
    pub fn narrows(&self) -> bool {
        !self.query.is_empty()
    }

    /// What typing adds to.
    pub fn kept(&self) -> &str {
        if self.marked { "" } else { &self.query }
    }

    /// How many rows stand before More: every one once it was opened, or when the session's (`ticked`) is past the first few.
    pub fn visible(&self, rows: &[ModelRow], ticked: Option<usize>) -> usize {
        visible_count(rows, self.more || ticked.is_some_and(|at| at >= visible_count(rows, false)))
    }

    /// The rows the panel shows, as places in `rows`: those before More that the search leaves.
    pub fn listed(&self, rows: &[ModelRow], ticked: Option<usize>) -> Vec<usize> {
        let shown = rows.iter().take(self.visible(rows, ticked)).enumerate();
        shown.filter(|(_, r)| finds(r, &self.query)).map(|(at, _)| at).collect()
    }

    /// The lit place: a row's, or `visible` for More.
    pub fn lit(&self, rows: &[ModelRow], ticked: Option<usize>) -> Option<usize> {
        let visible = self.visible(rows, ticked);
        let listed = self.listed(rows, ticked);
        let moved = match self.moved.as_ref() {
            Some(Lit::More) => (visible < rows.len()).then_some(visible),
            Some(Lit::Model(id)) => listed.iter().copied().find(|at| rows.get(*at).is_some_and(|r| r.value == *id)),
            None => None,
        };
        moved.or(if self.narrows() { listed.first().copied() } else { ticked })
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
    /// The search line holds this now.
    Query(String),
    /// ⌘A marks all the search line holds; an arrow lets go of it.
    Mark(bool),
    /// ⌘↵ or the footer's button: the session's choice becomes the default for new sessions; the panel closes.
    SaveDefault,
    /// Tab (⇧Tab `back`): a start screen's next (previous) provider tab, wrapping; once the session took a prompt, only an
    /// empty search line.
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
/// open (an IME, a bare modifier, a paste the search line takes).
pub fn menu_key(p: &Press, menu: &Menu, rows: &[ModelRow], ticked: Option<usize>, shown: &Shown) -> Option<MenuAction> {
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
    let command = (m.cmd || m.logo) && !(m.alt || m.ctrl || m.shift);
    if searched(rows) {
        if matches!(p.ev.key, Key::Command(_)) && p.letter_key('v', PhysicalKeyCode::KeyV) && !(m.alt || m.ctrl) {
            return None;
        }
        if let Some(action) = search_key(p, menu, command) {
            return Some(action);
        }
    }
    let visible = menu.visible(rows, ticked);
    let more = (visible < rows.len()).then_some(visible);
    let positions: Vec<usize> = menu.listed(rows, ticked).into_iter().chain(more).collect();
    let lit = menu.lit(rows, ticked);
    let at = positions.iter().position(|p| Some(*p) == lit);
    Some(match &p.ev.key {
        Key::Text(t) if plain && t.len() == 1 && t.chars().all(|c| c.is_ascii_digit()) => {
            let n = t.parse::<usize>().unwrap_or(0);
            if p.repeat || n == 0 || n > visible.min(9) { MenuAction::Swallow } else { MenuAction::Pick(n - 1) }
        }
        Key::Up | Key::Down if plain => {
            let next = match (p.ev.key == Key::Down, at) {
                (true, Some(at)) => positions.get(at + 1).or(positions.first()),
                (true, None) => positions.first(),
                (false, Some(at)) if at > 0 => positions.get(at - 1),
                (false, _) => positions.last(),
            };
            next.map_or(MenuAction::Swallow, |at| MenuAction::Highlight(*at))
        }
        Key::Left | Key::Right if plain => held(MenuAction::Step(p.ev.key == Key::Right)),
        Key::Enter if command => held(MenuAction::SaveDefault),
        Key::Enter if !(m.cmd || m.alt || m.shift || m.logo) => match lit.filter(|_| !p.repeat) {
            Some(at) if more == Some(at) => MenuAction::More,
            Some(row) => MenuAction::Pick(row),
            None => MenuAction::Swallow,
        },
        Key::Text(_) if bare && p.letter_key('u', PhysicalKeyCode::KeyU) && shown.ultracode.is_some() => held(MenuAction::Ultracode),
        Key::Text(_) if bare && p.letter_key('f', PhysicalKeyCode::KeyF) && shown.fast.is_some() => held(MenuAction::Fast),
        _ => MenuAction::Close { handled: false },
    })
}

/// What the search line takes: every key of a text field's, as the draft behind the panel must never hear one, and while
/// it narrows also the keys of what that hides.
fn search_key(p: &Press, menu: &Menu, command: bool) -> Option<MenuAction> {
    let m = p.ev.mods;
    let plain = !(m.cmd || m.alt || m.ctrl || m.logo);
    let chord = |letter, code| matches!(p.ev.key, Key::Command(_)) && p.letter_key(letter, code);
    let next = match &p.ev.key {
        Key::Text(t) if !(m.cmd || m.ctrl || m.logo) => typed(menu.kept(), t),
        Key::Backspace if m.cmd || m.logo => erased(menu.kept(), Erase::All),
        Key::Backspace if m.alt || m.ctrl => erased(menu.kept(), Erase::Word),
        Key::Backspace => erased(menu.kept(), Erase::Char),
        Key::Delete => menu.kept().to_owned(),
        Key::Left | Key::Right | Key::Home | Key::End if menu.marked => return Some(MenuAction::Mark(false)),
        Key::Left | Key::Right if plain && !menu.narrows() => return None,
        Key::Up | Key::Down if plain => return None,
        Key::Left | Key::Right | Key::Home | Key::End | Key::Up | Key::Down | Key::Text(_) => return Some(MenuAction::Swallow),
        Key::Enter if m.shift || m.alt || (command && menu.narrows()) => return Some(MenuAction::Swallow),
        _ if chord('a', PhysicalKeyCode::KeyA) && menu.narrows() => return Some(MenuAction::Mark(true)),
        _ if FIELD_CHORDS.into_iter().any(|(letter, code)| chord(letter, code)) => return Some(MenuAction::Swallow),
        _ => return None,
    };
    Some(if next == menu.query && !menu.marked { MenuAction::Swallow } else { MenuAction::Query(next) })
}

/// Select all, copy, cut, and undo with redo.
const FIELD_CHORDS: [(char, PhysicalKeyCode); 4] =
    [('a', PhysicalKeyCode::KeyA), ('c', PhysicalKeyCode::KeyC), ('x', PhysicalKeyCode::KeyX), ('z', PhysicalKeyCode::KeyZ)];

/// The panel after `action`: its highlight, More and its search line are its own.
pub fn reduce(menu: &Menu, action: &MenuAction, rows: &[ModelRow], ticked: Option<usize>) -> Menu {
    let visible = menu.visible(rows, ticked);
    let model = |at: usize| rows.get(at).map(|r| Lit::Model(r.value.clone()));
    let mut next = menu.clone();
    match action {
        MenuAction::Highlight(at) => next.moved = if *at < visible { model(*at) } else { Some(Lit::More) },
        MenuAction::More => {
            next.more = true;
            // The first row it brings takes More's place.
            next.moved = if menu.moved == Some(Lit::More) { model(visible) } else { next.moved };
        }
        MenuAction::Query(query) => next = Menu { query: query.clone(), more: menu.more, ..Menu::default() },
        MenuAction::Mark(on) => next.marked = *on,
        _ => {}
    }
    next
}
