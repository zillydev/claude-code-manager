//! A turn's actions: Fork from here (not on a slash command), Bookmark or Remove bookmark, and Copy as image, under the
//! ⋯ on a prompt's, a reply's or a command's head or at a right-click on any turn (another says `No actions`); and the
//! head's `copy id`. The menu captures its row at the press and every item reads only that.

use ccm_domain::Provider;
use ccm_domain::backend::MetaCommand;
use ccm_domain::backend::transcript::{Turn, TurnKind};
use ccm_domain::marks::bookmark_toggles;
use rune::{KeyEvent, Tx};

use super::capture::Look;
use super::menus::navigate;
use super::moment::{self, Moment};
use super::overlays::Surface;
use super::row_menu::{MenuAnchor, POINT_KEY};
use super::transcript::{RowKind, acts};
use super::{State, keys};
use crate::tokens::transcript::delay;

#[derive(Clone, Debug, PartialEq)]
pub struct TurnMenu {
    /// The row's element key.
    pub row: String,
    pub anchor: MenuAnchor,
    pub look: Look,
}

impl TurnMenu {
    pub fn anchor_key(&self) -> String {
        match self.anchor {
            MenuAnchor::Point(_) => POINT_KEY.to_owned(),
            MenuAnchor::More => more_key(&self.row),
        }
    }
}

/// Row `row`'s ⋯, which its menu hangs under.
pub fn more_key(row: &str) -> String {
    format!("turn-more:{row}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnAction {
    Fork,
    Bookmark,
    RemoveBookmark,
    CopyImage,
}

impl TurnAction {
    pub fn key(self) -> &'static str {
        match self {
            TurnAction::Fork => "turn-fork",
            TurnAction::Bookmark | TurnAction::RemoveBookmark => "turn-bookmark",
            TurnAction::CopyImage => "turn-copy-image",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TurnAction::Fork => "Fork from here",
            TurnAction::Bookmark => "Bookmark",
            TurnAction::RemoveBookmark => "Remove bookmark",
            TurnAction::CopyImage => "Copy as image",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            TurnAction::Fork => "Create a new session ending at this message, with the history up to here (pre-compaction included)",
            TurnAction::Bookmark | TurnAction::RemoveBookmark => {
                "Flag this message: it gets a tick beside the scrollbar, and is listed in the sidebar bookmark browser"
            }
            TurnAction::CopyImage => "Copy this message to the clipboard as a PNG, as it is shown",
        }
    }
}

impl State {
    /// Opens row `row`'s actions in place of any other menu, noting the look the transcript draws in now (`dark`, and
    /// the reading column's width at the scroll's last layout) for Copy as image.
    pub fn open_turn_menu(&mut self, row: String, anchor: MenuAnchor, dark: bool) {
        let t = crate::tokens::theme(self.config(), dark);
        let text_w = self.transcript.text_w(&t).or(t.reading_w).unwrap_or_default();
        self.open_menu_surface(Surface::TurnMenu(TurnMenu { row, anchor, look: Look { dark, text_w } }));
    }

    pub fn turn_menu(&self) -> Option<&TurnMenu> {
        self.overlays.layers().iter().rev().find_map(|l| match &l.surface {
            Surface::TurnMenu(m) => Some(m),
            _ => None,
        })
    }

    /// Row `row`'s turn when it is one with actions (`transcript::acts`).
    pub fn acting_turn(&self, row: &str) -> Option<&Turn> {
        let tv = &self.transcript;
        let r = tv.rows().iter().find(|r| r.key == row).filter(|r| matches!(r.kind, RowKind::Turn(_)))?;
        tv.turns().get(r.turn).filter(|t| acts(&t.kind))
    }

    /// What row `row`'s menu offers; nothing for a turn without actions.
    pub fn turn_actions(&self, row: &str) -> Vec<TurnAction> {
        let Some(turn) = self.acting_turn(row) else { return Vec::new() };
        let marked = self.bookmarks().iter().any(|b| *b == turn.uuid || turn.uuids.contains(b));
        let bookmark = if marked { TurnAction::RemoveBookmark } else { TurnAction::Bookmark };
        // A CLI that forks its own sessions cuts only where the turn names its fork point (a Codex turn that ended). A
        // command's cut would drop its skill body and printed output, which follow its echo, so it offers no fork.
        let native = self.shown_provider().is_some_and(Provider::forks_natively);
        let command = matches!(turn.kind, TurnKind::Command { .. });
        let fork = (!command && (!native || turn.fork_uuid.is_some())).then_some(TurnAction::Fork);
        fork.into_iter().chain([bookmark, TurnAction::CopyImage]).collect()
    }

    /// Whether `action` can be taken now: Copy as image waits for a running copy, a fork for its own answer.
    pub fn turn_action_enabled(&self, row: &str, action: TurnAction) -> bool {
        match action {
            TurnAction::Fork => !self.forking(row),
            TurnAction::CopyImage => !self.capturing(),
            TurnAction::Bookmark | TurnAction::RemoveBookmark => true,
        }
    }

    /// Takes `action` on the menu's row and closes the menu.
    pub fn take_turn_action(&mut self, menu: &TurnMenu, action: TurnAction) {
        self.close_menu();
        if !self.turn_action_enabled(&menu.row, action) {
            return;
        }
        match action {
            TurnAction::Fork => self.fork_from(&menu.row),
            TurnAction::Bookmark | TurnAction::RemoveBookmark => self.toggle_bookmark(&menu.row),
            TurnAction::CopyImage => self.copy_image(&menu.row, menu.look),
        }
    }

    /// The open session's bookmarked message uuids.
    fn bookmarks(&self) -> &[String] {
        let id = self.transcript.session();
        id.and_then(|id| self.data.meta.sessions.get(id.as_str())).map_or(&[], |m| m.bookmarks.as_slice())
    }

    /// Bookmarks row `row`'s turn, or clears every bookmark its lines hold.
    pub fn toggle_bookmark(&mut self, row: &str) {
        let (Some(turn), Some(session)) = (self.acting_turn(row), self.transcript.session().cloned()) else { return };
        for message in bookmark_toggles(&turn.uuid, &turn.uuids, self.bookmarks()) {
            self.shared.edit_meta(MetaCommand::ToggleBookmark { session: session.clone(), message });
        }
    }

    /// `copy id`: row `row`'s head uuid to the clipboard, and `copied ✓` for a moment.
    pub fn copy_message_id(&mut self, row: &str, tx: &mut Tx) {
        let Some(turn) = self.acting_turn(row) else { return };
        tx.copy(turn.uuid.clone());
        self.id_copied = Some(Moment::new(row.to_owned()));
        self.shared.wake(&self.key);
    }

    pub fn id_copied(&self, row: &str) -> bool {
        self.id_copied.as_ref().is_some_and(|m| m.what == row)
    }

    /// Ends the head's `copied ✓` and a copy's outcome once their moments pass, and puts a finished copy on the
    /// clipboard; true when what draws changed.
    pub(super) fn flush_turn_actions(&mut self, now: f64, tx: &mut Tx) -> bool {
        moment::flush(&mut self.id_copied, delay::COPIED, now, tx) | self.flush_capture(now, tx)
    }
}

/// The turn menu's `on_key_preview`: ↑/↓ and Return work it, and every other key goes to the window's keymap.
pub fn on_turn_menu_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(menu) = s.turn_menu().cloned() else { return keys::on_preview(s, ev, tx) };
    let actions = s.turn_actions(&menu.row);
    let keys: Vec<&'static str> = actions.iter().map(|a| a.key()).collect();
    let key = move |at: usize| keys.get(at).copied().unwrap_or_default().to_owned();
    navigate(s, ev, tx, actions.len(), key, |s, at, _tx| {
        if let Some(action) = actions.get(at).copied() {
            s.take_turn_action(&menu, action);
        }
    })
}
