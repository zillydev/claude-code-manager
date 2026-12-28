//! The window's overlay stack (dialogs and menus, each with an id, newest on top), the multi-selection beneath them,
//! where keyboard focus sits, and the `EscSnapshot` the domain's Escape resolver reads; the action it picks is taken
//! here.

use ccm_domain::backend::ChatCommand;
use ccm_domain::backend::chat::RunState;
use ccm_domain::backend::transcript::ImageSource;
use ccm_domain::machines::focus::escape::{EscAction, EscSnapshot, KeyFocus, Overlay, OverlayKind, TurnActivity, resolve_escape};
use ccm_domain::machines::queue::ComposerTurn;
use ccm_domain::{SessionId, SessionState};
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
    /// The open session's spawned workers, under the header's Workers button.
    Workers,
    /// The conversations in the shown automation's workspace, under its Sessions button.
    AutomationSessions,
    /// How the shown automation is set up, under its Details button.
    AutomationDetails,
    /// Rename, Tags… or Note… for one session.
    Editor(Editor),
    /// Asks before deleting these sessions.
    ConfirmDelete(Vec<SessionId>),
    /// A transcript image (by its id in the transcript's images) and its snapshot status shown over the window.
    Lightbox(u64, ImageSource),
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
            | Surface::Lightbox(..)
            | Surface::Lineage(_) => OverlayKind::Modal,
            Surface::Menu(_)
            | Surface::RowMenu(_)
            | Surface::TurnMenu(_)
            | Surface::Details
            | Surface::Workers
            | Surface::AutomationSessions
            | Surface::AutomationDetails => OverlayKind::Menu,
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
/// The dock's `/` menu and model menu over the box, and the ⌘/ keys sheet over everything, like the find popup.
const SLASH_MENU: u64 = u64::MAX - 1;
const MODEL_MENU: u64 = u64::MAX - 2;
const KEYS_SHEET: u64 = u64::MAX - 3;
const TASKS_PANEL: u64 = u64::MAX - 4;
const STASH_POPOVER: u64 = u64::MAX - 5;
/// The sidebar's Usage popover, over the list and under every surface.
const USAGE_POPOVER: u64 = u64::MAX - 6;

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
        let menu = |open: bool, id| open.then_some(Overlay { kind: OverlayKind::Menu, id });
        let dock = [
            (self.chat.slash.is_some(), SLASH_MENU),
            (self.chat.model.is_some(), MODEL_MENU),
            (self.chat.tasks.is_some(), TASKS_PANEL),
            (self.chat.stash.is_some(), STASH_POPOVER),
        ];
        let dock = dock.into_iter().filter_map(|(open, id)| menu(open, id));
        let usage = menu(self.usage.open, USAGE_POPOVER);
        let sheet = self.chat.keys_open.then_some(Overlay { kind: OverlayKind::Modal, id: KEYS_SHEET });
        // A rewound branch draws no card and has no turn of its own: Escape and the stop chords leave the tip's alone.
        let live = !self.transcript.branched();
        EscSnapshot {
            overlays: selection.into_iter().chain(popup).chain(usage).chain(dock).chain(layers).chain(sheet).collect(),
            find_open: self.find_bar.is_open(),
            card_shown: live && self.chat().is_some_and(|c| c.lock.head().is_some()),
            focus: self.focus,
            composer_has_text: !self.chat.draft.text.trim().is_empty(),
            ime_composing: self.chat.draft.is_composing(),
            turn: if live { self.turn() } else { TurnActivity::Idle },
        }
    }

    /// What the window's session's turn is doing, by its host's state: work that outlived its turn is no turn to stop.
    pub fn turn(&self) -> TurnActivity {
        let Some(active) = &self.active else { return TurnActivity::Idle };
        let mut outlived = false;
        if let Some(chat) = self.chat() {
            match chat.run {
                RunState::Running if chat.composer_turn() == ComposerTurn::WaitingOnTasks => return TurnActivity::Idle,
                RunState::Running => return TurnActivity::Running,
                RunState::RequiresAction => return TurnActivity::AwaitingInput,
                RunState::Idle if chat.starting() => return TurnActivity::Starting,
                RunState::Idle => outlived = chat.outlived(),
            }
        }
        let state = self.data.activity_of(active).map(|a| a.state).or_else(|| self.data.row(active).map(|r| r.state));
        match state {
            Some(SessionState::Running) if !outlived => TurnActivity::Running,
            Some(SessionState::AwaitingInput) => TurnActivity::AwaitingInput,
            Some(SessionState::Running | SessionState::Background | SessionState::Idle) | None => TurnActivity::Idle,
        }
    }

    /// Escape: the one action the resolver picks, taken; false when Escape passes on to the focused control.
    pub fn escape(&mut self, tx: &mut Tx) -> bool {
        self.take(resolve_escape(&self.esc_snapshot_at(tx)), tx)
    }

    /// `esc_snapshot` as a key that arrived now reads it: focus where the key landed (`key_focus`).
    pub fn esc_snapshot_at(&self, tx: &Tx) -> EscSnapshot {
        EscSnapshot { focus: self.key_focus(tx), ..self.esc_snapshot() }
    }

    /// Where a key landed: the focus a field, the card or a queue row reported, else, for a Tab-focused button (which
    /// reports none), the region it sits in: the dock, the transcript, or anywhere else.
    pub fn key_focus(&self, tx: &Tx) -> KeyFocus {
        if self.focus != KeyFocus::Body || tx.focused().is_none() {
            return self.focus;
        }
        if tx.focus_within(super::chat::DOCK) {
            KeyFocus::Dock
        } else if tx.focus_within(super::transcript::SCROLL) {
            KeyFocus::Transcript
        } else {
            KeyFocus::Other
        }
    }

    pub(super) fn take(&mut self, action: EscAction, tx: &mut Tx) -> bool {
        match action {
            EscAction::CloseMenu(FIND_POPUP) => self.dismiss_find_popup(),
            EscAction::CloseMenu(SLASH_MENU) => self.close_slash(),
            EscAction::CloseMenu(MODEL_MENU) => self.close_model_menu(),
            EscAction::CloseMenu(TASKS_PANEL) => self.close_tasks(),
            EscAction::CloseMenu(STASH_POPOVER) => self.close_stash(),
            EscAction::CloseMenu(USAGE_POPOVER) => self.close_usage(),
            EscAction::CloseModal(KEYS_SHEET) => std::mem::take(&mut self.chat.keys_open),
            EscAction::CloseModal(id) | EscAction::CloseMenu(id) => {
                let closed = self.overlays.close(id);
                if closed && !self.overlays.layers().iter().any(|l| matches!(l.surface, Surface::Lightbox(..))) {
                    self.lightbox.reset();
                }
                closed
            }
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
    pub(super) fn stop(&mut self) -> bool {
        if self.active.is_none() {
            return false;
        }
        self.send_chat(ChatCommand::Stop);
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
