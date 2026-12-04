//! The window's overlay stack (dialogs and menus, each with an id, newest on top), the multi-selection beneath them,
//! where keyboard focus sits, and the `EscSnapshot` the domain's Escape resolver reads; the action it picks is taken
//! here.

use ccm_domain::backend::ChatCommand;
use ccm_domain::machines::focus::escape::{EscAction, EscSnapshot, KeyFocus, Overlay, OverlayKind, TurnActivity, resolve_escape};
use ccm_domain::{Command, SessionId, SessionState};
use rune::Tx;

use super::State;
use super::editors::Editor;
use super::guard::Guard;
use super::menus::Menu;
use super::row_menu::RowMenu;
use super::turn_menu::TurnMenu;

/// Something drawn over the shell.
#[derive(Clone, Debug, PartialEq)]
pub enum Surface {
    Settings,
    /// The close guard's dialog.
    Guard(Guard),
    /// A drawn menu under its trigger.
    Menu(Menu),
    /// A session's actions, under a right-click or its ⋯.
    RowMenu(RowMenu),
    /// A transcript turn's actions, under a right-click on it or its head's ⋯.
    TurnMenu(TurnMenu),
    /// The open session's details, under the header's Details button.
    Details,
    /// Rename, Tags… or Note… for one session.
    Editor(Editor),
    /// Asks before deleting these sessions.
    ConfirmDelete(Vec<SessionId>),
    /// A transcript image (by its id in the transcript's images) shown as large as the window lets it.
    Lightbox(u64),
    /// The fork and copy family of a session.
    Lineage(SessionId),
}

impl Surface {
    fn kind(&self) -> OverlayKind {
        match self {
            Surface::Settings
            | Surface::Guard(_)
            | Surface::Editor(_)
            | Surface::ConfirmDelete(_)
            | Surface::Lightbox(_)
            | Surface::Lineage(_) => OverlayKind::Modal,
            Surface::Menu(_) | Surface::RowMenu(_) | Surface::TurnMenu(_) | Surface::Details => OverlayKind::Menu,
        }
    }

    pub fn is_menu(&self) -> bool {
        self.kind() == OverlayKind::Menu
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub id: u64,
    pub surface: Surface,
}

/// Open surfaces, bottom first.
#[derive(Clone, Debug, Default)]
pub struct Overlays {
    stack: Vec<Layer>,
    next: u64,
}

/// The resolver's id for the multi-selection, which sits under every surface.
const SELECTION: u64 = 0;
/// The find field's popup, over the selection and under every surface; never an id `Overlays::open` hands out.
const FIND_POPUP: u64 = u64::MAX;

impl Overlays {
    /// Opens `surface` on top, or brings it there if open; its id.
    pub fn open(&mut self, surface: Surface) -> u64 {
        if let Some(at) = self.stack.iter().position(|l| l.surface == surface) {
            let layer = self.stack.remove(at);
            let id = layer.id;
            self.stack.push(layer);
            return id;
        }
        self.next += 1;
        self.stack.push(Layer { id: self.next, surface });
        self.next
    }

    /// Whether a layer with `id` was open.
    pub fn close(&mut self, id: u64) -> bool {
        let before = self.stack.len();
        self.stack.retain(|l| l.id != id);
        self.stack.len() != before
    }

    pub fn close_surface(&mut self, surface: &Surface) {
        self.close_where(|s| s == surface);
    }

    pub fn close_where(&mut self, closes: impl Fn(&Surface) -> bool) {
        self.stack.retain(|l| !closes(&l.surface));
    }

    pub fn is_open(&self, surface: &Surface) -> bool {
        self.stack.iter().any(|l| l.surface == *surface)
    }

    pub fn layers(&self) -> &[Layer] {
        &self.stack
    }
}

impl State {
    /// The header's Details button: opens the open session's details in place of any menu, or closes them.
    pub fn toggle_details(&mut self) {
        if self.overlays.is_open(&Surface::Details) {
            self.overlays.close_surface(&Surface::Details);
        } else {
            self.close_menu();
            self.overlays.open(Surface::Details);
        }
    }

    pub fn details_open(&self) -> bool {
        self.overlays.is_open(&Surface::Details)
    }

    /// What Escape and the stop chords see in this window.
    pub fn esc_snapshot(&self) -> EscSnapshot {
        let selection = (!self.selection.is_empty()).then_some(Overlay { kind: OverlayKind::Selection, id: SELECTION });
        let popup = self.find_popup_open().then_some(Overlay { kind: OverlayKind::Menu, id: FIND_POPUP });
        let layers = self.overlays.stack.iter().map(|l| Overlay { kind: l.surface.kind(), id: l.id });
        EscSnapshot {
            overlays: selection.into_iter().chain(popup).chain(layers).collect(),
            find_open: self.find_bar.is_open(),
            focus: self.focus,
            turn: self.turn(),
            ..EscSnapshot::default()
        }
    }

    /// What the window's session is doing, by its host's state.
    pub fn turn(&self) -> TurnActivity {
        let Some(active) = &self.active else { return TurnActivity::Idle };
        let state = self.data.activity_of(active).map(|a| a.state).or_else(|| self.data.row(active).map(|r| r.state));
        match state {
            Some(SessionState::Running) => TurnActivity::Running,
            Some(SessionState::AwaitingInput) => TurnActivity::AwaitingInput,
            Some(SessionState::Idle) | None => TurnActivity::Idle,
        }
    }

    /// Escape: the one action the resolver picks, taken; false when Escape passes on to the focused control.
    pub fn escape(&mut self, tx: &mut Tx) -> bool {
        self.take(resolve_escape(&self.esc_snapshot()), tx)
    }

    pub(super) fn take(&mut self, action: EscAction, tx: &mut Tx) -> bool {
        match action {
            EscAction::CloseMenu(FIND_POPUP) => self.dismiss_find_popup(),
            EscAction::CloseModal(id) | EscAction::CloseMenu(id) => self.overlays.close(id),
            EscAction::ClearSelection(_) => {
                self.selection.clear();
                true
            }
            EscAction::CloseFind => self.close_find(tx),
            EscAction::Stop => self.stop(),
            EscAction::BlurComposer => {
                tx.blur();
                true
            }
            EscAction::Nothing => false,
        }
    }

    /// Stops the active session's turn; its drafts and waiting prompts stay.
    fn stop(&mut self) -> bool {
        let Some(session) = self.active.clone() else { return false };
        self.shared.send(Command::Chat { session, window: self.key.to_string(), command: ChatCommand::Stop });
        true
    }

    /// A field's `on_focus_change`: the focus model the resolver reads.
    pub fn focus_moved(&mut self, to: KeyFocus, focused: bool) {
        if focused {
            self.focus = to;
        } else if self.focus == to {
            self.focus = KeyFocus::Body;
        }
    }
}
