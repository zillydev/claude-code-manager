//! A session's actions menu, opened by a right-click on its row or the open session's header, or by the row's ⋯: Rename,
//! Regenerate title, Tags…, Note…, Copy link, a worker's Keep in sidebar or Return to workers, Archive or Unarchive, and Delete. On a row inside a pick of several,
//! Archive and Delete take the whole pick, as Finder does; the others name the one row. Opening it reads a failed title's line away.

use ccm_domain::SessionId;
use ccm_domain::deep_link::DeepLink;
use rune::{KeyEvent, PointerPress, Tx};

use super::editors::Edit;
use super::menus::navigate;
use super::overlays::Surface;
use super::{State, keys};

/// What the menu opens under.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuAnchor {
    /// Where a right-click landed, in window points.
    Point(PointerPress),
    /// The row's ⋯.
    More,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RowMenu {
    pub session: SessionId,
    pub anchor: MenuAnchor,
}

/// The element a right-click's menu anchors to, mounted at the press.
pub const POINT_KEY: &str = "row-menu-point";

/// A row's ⋯, keyed by its session so the menu anchors under the right one.
pub fn more_key(session: &SessionId) -> String {
    format!("more:{session}")
}

impl RowMenu {
    pub fn anchor_key(&self) -> String {
        match self.anchor {
            MenuAnchor::Point(_) => POINT_KEY.to_owned(),
            MenuAnchor::More => more_key(&self.session),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowAction {
    Rename,
    /// `Regenerating title…`, disabled, while one is out for the session.
    RegenerateTitle {
        out: bool,
    },
    Tags,
    Note,
    CopyLink,
    /// An attached worker becomes a row of its own.
    Keep,
    /// A worker kept in the sidebar goes back under the session that spawned it.
    Return,
    Archive(Vec<SessionId>),
    Unarchive(Vec<SessionId>),
    Delete(Vec<SessionId>),
}

impl RowAction {
    pub fn key(&self) -> &'static str {
        match self {
            RowAction::Rename => "action-rename",
            RowAction::RegenerateTitle { .. } => "action-regenerate-title",
            RowAction::Tags => "action-tags",
            RowAction::Note => "action-note",
            RowAction::CopyLink => "action-copy-link",
            RowAction::Keep => "action-keep",
            RowAction::Return => "action-return",
            RowAction::Archive(_) => "action-archive",
            RowAction::Unarchive(_) => "action-unarchive",
            RowAction::Delete(_) => "action-delete",
        }
    }

    pub fn label(&self) -> String {
        match self {
            RowAction::Rename => "Rename".to_owned(),
            RowAction::RegenerateTitle { out: false } => "Regenerate title".to_owned(),
            RowAction::RegenerateTitle { out: true } => "Regenerating title…".to_owned(),
            RowAction::Tags => "Tags…".to_owned(),
            RowAction::Note => "Note…".to_owned(),
            RowAction::CopyLink => "Copy link".to_owned(),
            RowAction::Keep => "Keep in sidebar".to_owned(),
            RowAction::Return => "Return to workers".to_owned(),
            RowAction::Archive(sessions) if sessions.len() > 1 => format!("Archive {} sessions", sessions.len()),
            RowAction::Archive(_) => "Archive".to_owned(),
            RowAction::Unarchive(sessions) if sessions.len() > 1 => format!("Unarchive {} sessions", sessions.len()),
            RowAction::Unarchive(_) => "Unarchive".to_owned(),
            RowAction::Delete(sessions) if sessions.len() > 1 => format!("Delete {} sessions…", sessions.len()),
            RowAction::Delete(_) => "Delete…".to_owned(),
        }
    }

    pub fn enabled(&self) -> bool {
        !matches!(self, RowAction::RegenerateTitle { out: true })
    }
}

impl State {
    /// Opens `session`'s actions in place of any other menu.
    pub fn open_row_menu(&mut self, session: SessionId, anchor: MenuAnchor) {
        self.shared.title_failure_read(&session);
        self.refresh();
        self.open_menu_surface(Surface::RowMenu(RowMenu { session, anchor }));
    }

    pub fn row_menu(&self) -> Option<&RowMenu> {
        self.overlays.layers().iter().rev().find_map(|l| match &l.surface {
            Surface::RowMenu(m) => Some(m),
            _ => None,
        })
    }

    /// The menu's actions for `session`; Archive and Delete take the pick when the session is one of several picked.
    pub fn row_actions(&self, session: &SessionId) -> Vec<RowAction> {
        let pick = self.selection.len() > 1 && self.selection.contains(session);
        let targets = if pick { self.selection.iter().cloned().collect() } else { vec![session.clone()] };
        let graph = self.workers.graph();
        let moved = match (graph.is_attached(session), graph.is_promoted_worker(session)) {
            (true, _) => Some(RowAction::Keep),
            (false, true) => Some(RowAction::Return),
            (false, false) => None,
        };
        let regenerate = RowAction::RegenerateTitle { out: self.data.retitling(session) };
        let actions = [RowAction::Rename, regenerate, RowAction::Tags, RowAction::Note, RowAction::CopyLink];
        actions.into_iter().chain(moved).chain(self.archive_action(&targets)).chain([RowAction::Delete(targets)]).collect()
    }

    /// Takes `action` on `session` and closes the menu; a disabled one does nothing.
    pub fn take_row_action(&mut self, session: SessionId, action: RowAction, tx: &mut Tx) {
        if !action.enabled() {
            return;
        }
        self.close_menu();
        match action {
            RowAction::Rename => self.start_rename(session),
            RowAction::RegenerateTitle { .. } => {
                // A row with no prompt line grows one, which could push its last line under the list's edge.
                self.owe_reveal(Some(session.clone()));
                self.shared.regenerate_title(session);
                self.refresh();
            }
            RowAction::Tags => self.open_editor(session, Edit::Tags),
            RowAction::Note => self.open_editor(session, Edit::Note),
            RowAction::CopyLink => tx.copy(DeepLink::Session(session).to_url()),
            RowAction::Keep => self.set_promoted(session, true),
            RowAction::Return => self.set_promoted(session, false),
            RowAction::Archive(sessions) => self.archive_sessions(&sessions),
            RowAction::Unarchive(sessions) => self.unarchive_sessions(&sessions),
            RowAction::Delete(sessions) => self.ask_delete_of(sessions),
        }
    }
}

/// The actions menu's `on_key_preview`: ↑/↓ and Return work it, and every other key goes to the window's keymap.
pub fn on_row_menu_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(session) = s.row_menu().map(|m| m.session.clone()) else { return keys::on_preview(s, ev, tx) };
    let actions = s.row_actions(&session);
    let keys: Vec<&'static str> = actions.iter().map(RowAction::key).collect();
    let key = move |at: usize| keys.get(at).copied().unwrap_or_default().to_owned();
    navigate(s, ev, tx, actions.len(), key, |s, at, tx| {
        if let Some(action) = actions.into_iter().nth(at) {
            s.take_row_action(session, action, tx);
        }
    })
}
