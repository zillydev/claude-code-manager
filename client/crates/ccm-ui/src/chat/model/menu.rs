//! The ⌥P menu's keys and state (`model.ts` `menuKey`, `reduceMenu`, `choiceOf`, `pickOf`, `changes`, `saveOf`): a
//! number or Enter picks a row as the default for new sessions, Tab moves to "This session only", ←/→ step the strip,
//! U stages Claude's ultracode. A pick writes the session's pick, sends what changed to a running host, and (for the
//! default) saves the provider's, never with ultracode.

use ccm_domain::Provider;
use ccm_domain::backend::chat::ChatCommand;
use ccm_domain::backend::composer::Pick;
use rune::{Key, PhysicalKeyCode};

use super::{MAX, ModelRow, Shown, Strip, fit, step_level, strip, visible_count};
use crate::chat::keys::Press;

/// What the menu opened for: ⌥P or `/model`, or `/effort` (whose own row changes only the effort).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Model,
    Effort,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Saved as the provider's default too.
    Default,
    Session,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub part: Part,
    /// The highlighted position: a row, or `visible` for More.
    pub active: Option<usize>,
    /// The session's row when the menu opened.
    pub opened: Option<usize>,
    pub more: bool,
    /// Tab focused the highlighted row's "This session only".
    pub session_button: bool,
    /// A level ←/→ chose, kept across rows.
    pub stepped: Option<String>,
    /// The ultracode U or a press staged, applied by the next pick; until then the row reads what answers now.
    pub toggled: Option<bool>,
}

impl Menu {
    /// Opened on the session's row, with every row shown when that one is past the first few.
    pub fn open(rows: &[ModelRow], current: Option<usize>, part: Part) -> Menu {
        let more = current.is_some_and(|c| c >= visible_count(rows, false));
        Menu { part, active: current, opened: current, more, session_button: false, stepped: None, toggled: None }
    }

    fn scope(&self) -> Scope {
        if self.session_button { Scope::Session } else { Scope::Default }
    }

    /// The level the strip shows on `row`: the stepped one, else what answers now, as the row takes it.
    pub fn level_on(&self, strip: Strip, levels: &[String], shown: &Shown) -> Option<String> {
        fit(strip, levels, self.stepped.as_deref().or(shown.level(strip)))
    }

    /// The ultracode the toggle shows: the staged one, else what answers now; `None` while the CLI offers none.
    pub fn ultracode_on(&self, shown: &Shown) -> Option<bool> {
        shown.ultracode.map(|live| self.toggled.unwrap_or(live))
    }

    /// Whether any of `rows` shows max now, so the max note keeps its room (`ModelMenu.tsx` `maxAnywhere`).
    pub fn max_shown(&self, rows: &[ModelRow], shown: &Shown) -> bool {
        rows.iter().any(|r| self.level_on(Strip::Effort, &r.efforts, shown).as_deref() == Some(MAX))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAction {
    /// Taken, nothing changes (a repeat, a number naming no row).
    Swallow,
    /// The menu closes; `handled` false lets the key go on to the box.
    Close {
        handled: bool,
    },
    Pick {
        row: usize,
        scope: Scope,
    },
    Highlight(usize),
    /// ← (`false`) or → on the highlighted row's strip.
    Step(bool),
    More,
    SessionButton(bool),
    /// U or a click on its row: ultracode flips, applied by the next pick.
    Ultracode,
}

impl MenuAction {
    /// Whether the key stops here.
    pub fn handled(&self) -> bool {
        !matches!(self, MenuAction::Close { handled: false })
    }
}

/// What a key does to the open menu (U only while `shown` offers ultracode); `None` leaves the key alone and the menu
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
    if rows.is_empty() {
        return Some(held(MenuAction::Close { handled: false }));
    }
    let visible = visible_count(rows, menu.more);
    let has_more = visible < rows.len();
    let positions = visible + usize::from(has_more);
    let on_more = has_more && menu.active == Some(visible);
    let on_row = menu.active.filter(|a| *a < visible);
    // Shift may ride along on the arrows and digits, as the Tauri menu reads them; Tab and Space take it bare.
    let plain = !(m.cmd || m.alt || m.ctrl || m.logo);
    let bare = plain && !m.shift;
    Some(match &p.ev.key {
        Key::Text(t) if plain && t.len() == 1 && t.chars().all(|c| c.is_ascii_digit()) => {
            let n = t.parse::<usize>().unwrap_or(0);
            if p.repeat || n == 0 || n > visible.min(9) {
                MenuAction::Swallow
            } else {
                MenuAction::Pick { row: n - 1, scope: menu.scope() }
            }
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
        Key::Left | Key::Right if plain => on_row.map_or(MenuAction::Swallow, |_| MenuAction::Step(p.ev.key == Key::Right)),
        Key::Enter if !(m.cmd || m.alt || m.shift || m.logo) => match (p.repeat, on_more, on_row) {
            (true, ..) => MenuAction::Swallow,
            (false, true, _) => MenuAction::More,
            (false, false, Some(row)) => MenuAction::Pick { row, scope: menu.scope() },
            (false, false, None) => MenuAction::Swallow,
        },
        Key::Tab if bare => match on_row {
            Some(_) if !p.repeat => MenuAction::SessionButton(!menu.session_button),
            _ => MenuAction::Swallow,
        },
        Key::Tab if menu.session_button && on_row.is_some() && plain => held(MenuAction::SessionButton(false)),
        Key::Text(t) if t == " " && bare && menu.session_button && on_row.is_some() => {
            held(MenuAction::Pick { row: on_row.unwrap_or_default(), scope: Scope::Session })
        }
        Key::Text(_) if bare && p.letter_key('u', PhysicalKeyCode::KeyU) && shown.ultracode.is_some() => held(MenuAction::Ultracode),
        _ => MenuAction::Close { handled: false },
    })
}

/// The menu after `action` (picks and closes are the caller's). `levels(row)` are a row's strip choices.
pub fn reduce(
    menu: &Menu,
    action: &MenuAction,
    strip: Strip,
    levels: &dyn Fn(usize) -> Vec<String>,
    shown: &Shown,
    visible: usize,
) -> Menu {
    let mut next = menu.clone();
    match action {
        MenuAction::Highlight(at) => {
            next.active = Some(*at);
            if *at >= visible {
                next.session_button = false;
            }
        }
        MenuAction::Step(up) => {
            if let Some(row) = menu.active.filter(|a| *a < visible) {
                let levels = levels(row);
                if !levels.is_empty() {
                    let from = menu.level_on(strip, &levels, shown);
                    next.stepped = step_level(strip, &levels, from.as_deref(), *up);
                }
            }
        }
        MenuAction::More => next.more = true,
        MenuAction::SessionButton(on) => next.session_button = *on,
        MenuAction::Ultracode => next.toggled = menu.ultracode_on(shown).map(|on| !on),
        MenuAction::Swallow | MenuAction::Close { .. } | MenuAction::Pick { .. } => {}
    }
    next
}

/// A pick: the row's model (none when `/effort` picked its own row), the strip's stepped level as the row takes it,
/// and the ultracode staged while offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub model: Option<String>,
    pub level: Option<String>,
    pub stepped: bool,
    pub scope: Scope,
    pub ultracode: Option<bool>,
}

pub fn choice(
    menu: &Menu,
    row: usize,
    rows: &[ModelRow],
    levels: &[String],
    provider: Provider,
    scope: Scope,
    shown: &Shown,
) -> Option<Choice> {
    let r = rows.get(row)?;
    let model_part = !(menu.part == Part::Effort && menu.opened == Some(row));
    let level = fit(strip(provider), levels, menu.stepped.as_deref());
    let stepped = menu.stepped.is_some();
    let ultracode = menu.toggled.filter(|_| shown.ultracode.is_some());
    Some(Choice { model: model_part.then(|| r.value.clone()), level, stepped, scope, ultracode })
}

/// The session's pick after `choice`: what it names, else what `before` held.
pub fn pick_of(before: Option<&Pick>, choice: &Choice, provider: Provider, now_ms: i64) -> Pick {
    let mut pick = before.cloned().unwrap_or_default();
    pick.at_ms = now_ms;
    if let Some(model) = &choice.model {
        pick.model = Some(model.clone());
    }
    if let Some(level) = &choice.level {
        match strip(provider) {
            Strip::Effort => pick.effort = Some(level.clone()),
            Strip::Mode => pick.mode = Some(level.clone()),
        }
    }
    if choice.ultracode.is_some() {
        pick.ultracode = choice.ultracode;
    }
    pick
}

/// What a running host is told: the model when it differs from what answers now, the pick's level (as `row_levels`
/// take it) when the user stepped to a new one or the model changed, then ultracode when the staged one differs from
/// what answers now, or again when on after either of those, since Claude turns it off when the level moves.
pub fn commands(choice: &Choice, next: &Pick, row_levels: &[String], applied: &Shown, provider: Provider) -> Vec<ChatCommand> {
    let mut out = Vec::new();
    let model_changed = choice.model.as_ref().is_some_and(|m| applied.model.as_ref() != Some(m));
    if model_changed {
        out.push(ChatCommand::SetModel { model: choice.model.clone() });
    }
    let s = strip(provider);
    let wanted = match s {
        Strip::Effort => next.effort.as_deref(),
        Strip::Mode => next.mode.as_deref(),
    };
    if let Some(level) = fit(s, row_levels, wanted)
        && ((choice.stepped && applied.level(s) != Some(level.as_str())) || model_changed)
    {
        out.push(match s {
            Strip::Effort => ChatCommand::SetEffort { effort: Some(level) },
            Strip::Mode => ChatCommand::SetMode { mode: level },
        });
    }
    if let Some(live) = applied.ultracode {
        let on = choice.ultracode.unwrap_or(live);
        if on != live || (on && !out.is_empty()) {
            out.push(ChatCommand::SetUltracode { on });
        }
    }
    out
}

/// What a default-scope pick saves for new sessions: neither `max` nor ultracode is ever saved; nothing when nothing is
/// left.
pub fn default_pick(pick: &Pick) -> Option<Pick> {
    let effort = pick.effort.clone().filter(|e| e != MAX);
    let saved = Pick { effort, ultracode: None, ..pick.clone() };
    (saved.model.is_some() || saved.effort.is_some() || saved.mode.is_some()).then_some(saved)
}
