//! The pane's own keys (`pane_key`): Esc and the stop chords for the resolver, the menus and lines ⌥P/⌥T/⌥O name,
//! paging from the box, Shift+Tab to the card or the queue, and keys that send focus to the box (a letter, ↑'s recall).

use ccm_domain::machines::focus::escape::{KeyFocus, StopChord};
use rune::Key;

use super::Press;

/// The pane's keys (`pane_key`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneKey {
    /// Bare Esc: the window's Escape stack (`focus::escape::resolve`).
    Escape,
    /// ⌘. or ⌃C: `focus::escape::stop_chord` decides.
    Stop(StopChord),
    KeysList,
    ModelMenu,
    /// ⌥B: the background tasks' panel.
    TasksPanel,
    /// ⌘S: stash the composer draft, or recall/open stashed prompts when empty.
    Stash,
    /// ⌥T and ⌥O: `THINKING_LINE` and `FAST_LINE`.
    Thinking,
    Fast,
    /// A held ⌥P, ⌥B, ⌥T or ⌥O.
    Swallow,
    PageUp,
    PageDown,
    FocusRequest,
    FocusQueue,
    /// Focus the box so the key lands there (a letter from the transcript; Enter with a card up).
    FocusComposer,
    /// Bare ↑ from the transcript with no card or dock menu up: the box's own ↑ (take-back, else recall), if it does anything.
    Recall,
}

/// Where the key landed, as `KeyFocus` names it, and what the pane holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaneCtx {
    pub focus: KeyFocus,
    /// The key landed on a button or link (not a field).
    pub control: bool,
    pub request: bool,
    pub queued: bool,
    /// The dock's model, `/` or tasks menu is open: Tab can leave it open with focus in the transcript.
    pub menu: bool,
}

pub fn pane_key(p: &Press, cx: PaneCtx) -> Option<PaneKey> {
    if p.composing {
        return None;
    }
    let m = p.ev.mods;
    let elsewhere = matches!(cx.focus, KeyFocus::Other | KeyFocus::FindField | KeyFocus::EscLocal);
    if p.is(&Key::Escape) && !(m.cmd || m.ctrl || m.alt || m.logo) {
        return Some(PaneKey::Escape);
    }
    if m.cmd && !m.ctrl {
        if !m.alt && !m.shift && !elsewhere && p.letter() == Some('s') {
            return Some(if p.repeat { PaneKey::Swallow } else { PaneKey::Stash });
        }
        return match &p.ev.key {
            Key::Command('.') => Some(PaneKey::Stop(StopChord::CmdPeriod)),
            Key::Command('/') => Some(PaneKey::KeysList),
            _ => None,
        };
    }
    if m.ctrl && !m.alt && !m.logo && p.letter() == Some('c') && matches!(p.ev.key, Key::Text(_)) {
        return Some(PaneKey::Stop(StopChord::CtrlC));
    }
    if let Some(c) = p.option_letter()
        && !elsewhere
    {
        return Some(match (p.repeat, c) {
            (true, _) => PaneKey::Swallow,
            (false, 'p') => PaneKey::ModelMenu,
            (false, 'b') => PaneKey::TasksPanel,
            (false, 't') => PaneKey::Thinking,
            (false, _) => PaneKey::Fast,
        });
    }
    if cx.focus == KeyFocus::Composer {
        return match &p.ev.key {
            Key::PageUp if !m.ctrl => Some(PaneKey::PageUp),
            Key::PageDown if !m.ctrl => Some(PaneKey::PageDown),
            Key::Tab if m.shift && cx.request => Some(PaneKey::FocusRequest),
            Key::Tab if m.shift && cx.queued => Some(PaneKey::FocusQueue),
            _ => None,
        };
    }
    let reading = cx.focus == KeyFocus::Body || (cx.focus == KeyFocus::Transcript && !cx.control);
    if p.enter() && p.no_mods() && cx.request && reading {
        return Some(PaneKey::FocusComposer);
    }
    if p.is(&Key::Up) && p.no_mods() && !cx.request && !cx.menu && reaches_box(cx.focus) {
        return Some(PaneKey::Recall);
    }
    let typed = p.printable().is_some_and(|c| c != ' ');
    (typed && reaches_box(cx.focus)).then_some(PaneKey::FocusComposer)
}

/// Where a typed letter, or a paste no field took, goes to the box from: the transcript or nothing.
pub fn reaches_box(focus: KeyFocus) -> bool {
    matches!(focus, KeyFocus::Transcript | KeyFocus::Body)
}
