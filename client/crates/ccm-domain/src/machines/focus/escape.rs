//! The per-window Escape resolver and the other stop chords. The view describes what the window shows as an
//! `EscSnapshot`; one key press then gives exactly one `EscAction`, taken by the topmost layer present, in the order
//! overlay (modal, menu or selection, newest first) → find bar → request card → composer → pane. No action touches a
//! draft: Esc and every stop chord leave the composer's text where it is.

/// One overlay that takes Esc while open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overlay {
    /// What closes when it takes Esc.
    pub kind: OverlayKind,
    /// The view's own handle for it, echoed in the close action.
    pub id: u64,
}

/// The kinds of overlay, each with its own close action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayKind {
    /// A dialog over the window (Settings, a confirm prompt).
    Modal,
    /// A menu or popover: context, dropdown, slash and model menus, the new-session menu, the details popover.
    Menu,
    /// The sidebar's multi-selection: Esc clears it before it can reach a running turn.
    Selection,
}

/// Where keyboard focus sits in the window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyFocus {
    Composer,
    Transcript,
    /// The dock but not the box: a request card, a queued prompt's row, a notice's button.
    Dock,
    /// The find bar's query field.
    FindField,
    /// A field that handles Esc itself (Settings' binary path reverts, the find bar's match-number field blurs); it
    /// keeps the key, so no overlay closes and no turn stops.
    EscLocal,
    #[default]
    Body,
    /// Any other control (a sidebar field, a menu's search): Esc there never reaches the pane's stop.
    Other,
}

/// What the window's session is doing, as the host machine reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TurnActivity {
    #[default]
    Idle,
    /// A prompt was sent and its turn is not heard to run yet, whether or not its host is.
    Starting,
    Running,
    /// The CLI is parked on a question or permission card, inside a turn.
    AwaitingInput,
}

impl TurnActivity {
    /// Whether a stop has a turn to end: anything but idle.
    pub fn can_stop(self) -> bool {
        !matches!(self, TurnActivity::Idle)
    }
}

/// What one window shows, as far as Esc and the stop chords care.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EscSnapshot {
    /// Open overlays in the order they were drawn, bottom first: the last one is on top.
    pub overlays: Vec<Overlay>,
    pub find_open: bool,
    /// A question or permission card is up in the dock.
    pub card_shown: bool,
    pub focus: KeyFocus,
    /// The composer holds text. No action depends on it: Esc never clears or moves a draft.
    pub composer_has_text: bool,
    /// An IME composition is active; its Esc cancels the composition and nothing else.
    pub ime_composing: bool,
    pub turn: TurnActivity,
}

/// The layer that takes an Esc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscLayer {
    Modal,
    Menu,
    Selection,
    FindBar,
    RequestCard,
    Composer,
    /// The chat pane itself, below everything.
    Pane,
}

/// What one key press does. None of these touches the composer's text or a stored draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscAction {
    CloseModal(u64),
    CloseMenu(u64),
    /// Clear the sidebar's multi-selection.
    ClearSelection(u64),
    CloseFind,
    /// Stop the running turn; a card the turn is parked on is withdrawn by the CLI with it.
    Stop,
    /// Take focus out of the composer, keeping its text.
    BlurComposer,
    Nothing,
}

/// The topmost layer present for Esc, or `None` when Esc passes (IME composition, an Esc-local field, nothing to do).
pub fn escape_layer(s: &EscSnapshot) -> Option<EscLayer> {
    resolve(s).map(|(layer, _)| layer)
}

/// The one action a bare Esc takes in this window.
pub fn resolve_escape(s: &EscSnapshot) -> EscAction {
    resolve(s).map_or(EscAction::Nothing, |(_, action)| action)
}

/// A find bar takes Esc only while its field has focus, so Esc in the composer still stops a reply with the bar open;
/// a card takes it only inside a turn, since stopping is how a card is dismissed; neither a card nor the pane stops a turn
/// while focus is elsewhere (a sidebar field, a control outside the chat), so Esc leaving a sidebar field never ends one.
fn resolve(s: &EscSnapshot) -> Option<(EscLayer, EscAction)> {
    if s.ime_composing || s.focus == KeyFocus::EscLocal {
        return None;
    }
    let running = s.turn.can_stop();
    if let Some(top) = s.overlays.last() {
        Some(match top.kind {
            OverlayKind::Modal => (EscLayer::Modal, EscAction::CloseModal(top.id)),
            OverlayKind::Menu => (EscLayer::Menu, EscAction::CloseMenu(top.id)),
            OverlayKind::Selection => (EscLayer::Selection, EscAction::ClearSelection(top.id)),
        })
    } else if s.find_open && s.focus == KeyFocus::FindField {
        Some((EscLayer::FindBar, EscAction::CloseFind))
    } else if s.card_shown && running && s.focus != KeyFocus::Other {
        Some((EscLayer::RequestCard, EscAction::Stop))
    } else if s.focus == KeyFocus::Composer {
        Some((EscLayer::Composer, if running { EscAction::Stop } else { EscAction::BlurComposer }))
    } else if running && s.focus != KeyFocus::Other {
        Some((EscLayer::Pane, EscAction::Stop))
    } else {
        None
    }
}

/// The stop chords besides Esc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopChord {
    /// ⌘. stops from anywhere in the window.
    CmdPeriod,
    /// ⌃C stops only from the composer, the transcript or the dock, so ⌃C in any other field stays the field's.
    CtrlC,
}

/// What a stop chord does: `Stop` inside a turn from a place it works, else `Nothing`.
pub fn stop_chord(chord: StopChord, s: &EscSnapshot) -> EscAction {
    let from_here = match chord {
        StopChord::CmdPeriod => true,
        StopChord::CtrlC => matches!(s.focus, KeyFocus::Composer | KeyFocus::Transcript | KeyFocus::Dock),
    };
    if from_here && !s.ime_composing && s.turn.can_stop() { EscAction::Stop } else { EscAction::Nothing }
}

#[cfg(test)]
mod tests;
