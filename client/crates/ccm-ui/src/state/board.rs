//! A workspace's open todos as this window acts on them, in the session header's popover and on the archive card: the
//! ones that live in it, then the ones it claimed from elsewhere, each listed once. A row dealt with here stays, with
//! what became of it and Undo, until its surface closes.

use std::collections::BTreeMap;

use ccm_domain::backend::projects::{ArchiveBlocker, Held};
use ccm_domain::backend::todos::{TodoCommand, TodoDoneBy, TodoItem, TodoOutcome, TodoScope, TodosDoc, UndoReceipt};
use rune::{TextEdit, Tx};

use super::State;
use crate::list::todos::scope_name;

/// What a board hangs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    Popover,
    /// The archive a workspace's todos refused.
    Card,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Tick,
    Claim,
    Release,
    /// To the workspace's repo, or its space when it has none.
    Move,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowState {
    Open,
    /// An act is out.
    Asked,
    /// What became of it, as its line says.
    Settled {
        how: String,
        done: bool,
        receipt: Option<UndoReceipt>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardRow {
    pub id: String,
    pub title: String,
    /// It lives in the workspace, claimed or not.
    pub own: bool,
    pub state: RowState,
}

#[derive(Clone, Debug)]
pub struct Board {
    pub on: On,
    pub workspace: String,
    pub rows: Vec<BoardRow>,
    pub cursor: Option<String>,
    /// The row opened in place, in the popover.
    pub opened: Option<String>,
    /// The groups the card shows whole: the workspace's own, and the claimed.
    pub whole: [bool; 2],
    /// What the last act did, or in red why it did not.
    pub says: Option<(String, bool)>,
}

/// Whether `item` is open and `workspace`'s to finish: it lives there or is claimed there.
fn held_by(item: &TodoItem, workspace: &str) -> bool {
    item.done_at_ms.is_none()
        && (item.workspace.as_deref() == Some(workspace) || item.claimed_by.as_ref().is_some_and(|c| c.workspace == workspace))
}

/// How many todos are open in or claimed by `workspace`.
pub fn open_in(doc: &TodosDoc, workspace: &str) -> usize {
    doc.items.iter().filter(|i| held_by(i, workspace)).count()
}

impl Board {
    fn new(on: On, workspace: &str, rows: Vec<BoardRow>, doc: &TodosDoc) -> Board {
        let (workspace, cursor) = (workspace.to_owned(), None);
        let mut board = Board { on, workspace, rows, cursor, opened: None, whole: [false; 2], says: None };
        board.follow(doc);
        board
    }

    pub fn row(&self, id: &str) -> Option<&BoardRow> {
        self.rows.iter().find(|r| r.id == id)
    }

    fn row_mut(&mut self, id: &str) -> Option<&mut BoardRow> {
        self.rows.iter_mut().find(|r| r.id == id)
    }

    pub fn group(&self, own: bool) -> impl Iterator<Item = &BoardRow> {
        self.rows.iter().filter(move |r| r.own == own)
    }

    /// The rows still to deal with.
    pub fn open(&self) -> usize {
        self.rows.iter().filter(|r| !matches!(r.state, RowState::Settled { .. })).count()
    }

    /// Takes the backlog's word: a todo something else dealt with leaves, a new one joins its group's top, and one that
    /// came back is open again.
    pub fn follow(&mut self, doc: &TodosDoc) {
        let mut held: Vec<&TodoItem> = doc.items.iter().filter(|i| held_by(i, &self.workspace)).collect();
        held.sort_by_key(|i| std::cmp::Reverse(i.updated_at_ms));
        self.rows.retain(|r| r.state != RowState::Open || held.iter().any(|i| i.id == r.id));
        let mut fresh = Vec::new();
        for item in held {
            let own = item.workspace.as_deref() == Some(self.workspace.as_str());
            match self.row_mut(&item.id) {
                Some(row) => {
                    row.title.clone_from(&item.title);
                    if matches!(row.state, RowState::Settled { .. }) || row.state == RowState::Open {
                        (row.own, row.state) = (own, RowState::Open);
                    }
                }
                None => fresh.push(BoardRow { id: item.id.clone(), title: item.title.clone(), own, state: RowState::Open }),
            }
        }
        self.rows.splice(0..0, fresh);
        self.rows.sort_by_key(|r| !r.own);
        self.cursor.take_if(|id| !self.rows.iter().any(|r| r.id == *id));
    }

    pub fn step(&mut self, down: bool, shown: &[String]) -> Option<String> {
        let here = self.cursor.as_ref().and_then(|id| shown.iter().position(|s| s == id));
        let to = match (here, down) {
            (None, true) => 0,
            (None, false) => return None,
            (Some(at), true) => (at + 1).min(shown.len().saturating_sub(1)),
            (Some(0), false) => {
                self.cursor = None;
                return None;
            }
            (Some(at), false) => at - 1,
        };
        self.cursor = shown.get(to).cloned();
        self.cursor.clone()
    }
}

/// What a Session window's ask of the backlog was for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::state) enum Asked {
    Row {
        id: String,
        act: Act,
    },
    /// A quick add in the workspace so keyed, and what the field held.
    Add {
        workspace: String,
        typed: String,
    },
    Undo,
}

#[derive(Default)]
pub struct Boards {
    board: Option<Board>,
    asked: BTreeMap<u64, Asked>,
    /// Half-typed quick adds by workspace, which outlive the popover.
    pub(in crate::state) quick: BTreeMap<String, TextEdit>,
    /// The quick add goes to the workspace's repo.
    pub(in crate::state) to_repo: bool,
    /// The shown session's workspace and how many todos it holds open.
    pub(in crate::state) here: Option<(String, usize)>,
    pub(in crate::state) spare: TextEdit,
}

impl State {
    pub fn board(&self) -> Option<&Board> {
        self.boards.board.as_ref()
    }

    /// How many of this window's asks of the backlog the store has not answered.
    #[doc(hidden)]
    pub fn todo_asks_for_test(&self) -> usize {
        self.boards.asked.len()
    }

    pub(in crate::state) fn board_mut(&mut self) -> Option<&mut Board> {
        self.boards.board.as_mut()
    }

    pub(in crate::state) fn open_board(&mut self, on: On, workspace: &str, blockers: &[ArchiveBlocker]) {
        let row =
            |b: &ArchiveBlocker| BoardRow { id: b.id.clone(), title: b.title.clone(), own: b.held == Held::Scoped, state: RowState::Open };
        let rows = blockers.iter().map(row).collect();
        // Before the backlog was read, the refusal is all there is to go by.
        let doc = if self.data.versions.todos > 0 { (*self.data.todos).clone() } else { return self.set_board(on, workspace, rows) };
        self.boards.board = Some(Board::new(on, workspace, rows, &doc));
    }

    fn set_board(&mut self, on: On, workspace: &str, rows: Vec<BoardRow>) {
        let board = Board { on, workspace: workspace.to_owned(), rows, cursor: None, opened: None, whole: [false; 2], says: None };
        self.boards.board = Some(board);
    }

    pub fn todo(&self, id: &str) -> Option<&TodoItem> {
        self.data.todos.items.iter().find(|i| i.id == id)
    }

    /// Where Move takes a todo of `workspace`: its repo, else its space.
    pub fn todo_home(&self, workspace: &str) -> Option<TodoScope> {
        let w = self.data.projects.workspace(workspace)?;
        let repo = w.linked_repo.clone().filter(|id| self.data.projects.repo(id).is_some());
        Some(repo.map_or_else(|| TodoScope::Space(w.space.clone()), TodoScope::Repo))
    }

    pub fn todo_home_name(&self, workspace: &str) -> String {
        self.todo_home(workspace).map(|scope| scope_name(&scope, &self.data.projects)).unwrap_or_default()
    }

    /// Whether this window's session holds `item`'s claim.
    pub fn holds_claim(&self, item: &TodoItem) -> bool {
        let session = item.claimed_by.as_ref().and_then(|c| c.session.as_deref());
        session.is_some() && session == self.active.as_ref().map(|id| id.as_str())
    }

    /// Does `act` to the board's row `id`, on the revision or claim it shows.
    pub fn board_act(&mut self, id: &str, act: Act) {
        let Some(board) = &self.boards.board else { return };
        let (workspace, open) = (board.workspace.clone(), board.row(id).is_some_and(|r| r.state == RowState::Open));
        if !open {
            return;
        }
        let Some(item) = self.todo(id) else {
            return self.board_says("The todos are not read yet", true);
        };
        let (id, revision) = (item.id.clone(), item.revision.clone());
        let (command, actor) = match act {
            Act::Tick => (TodoCommand::Done { id: id.clone(), revision }, TodoDoneBy::default()),
            Act::Move => (TodoCommand::ArchiveMove { id: id.clone(), revision, workspace }, TodoDoneBy::default()),
            Act::Release => {
                let Some(base) = item.claimed_by.clone() else { return };
                (TodoCommand::Release { id: id.clone(), base }, TodoDoneBy::default())
            }
            Act::Claim => {
                let base = item.claimed_by.clone();
                // Another session's claim is taken only as it was shown: the store refuses one that moved on.
                let force = base.as_ref().is_some_and(|c| c.session.is_some());
                let session = self.active.as_ref().map(|s| s.to_string());
                (TodoCommand::Claim { id: id.clone(), base, force }, TodoDoneBy { workspace: Some(workspace), session })
            }
        };
        let ask = self.shared.ask_todo(&self.key, actor, command);
        self.boards.asked.insert(ask, Asked::Row { id: id.clone(), act });
        if let Some(row) = self.board_mut().and_then(|b| b.row_mut(&id)) {
            row.state = RowState::Asked;
        }
    }

    /// Move all and Release all: the group's open rows as they are listed now.
    pub fn board_all(&mut self, own: bool) {
        let act = if own { Act::Move } else { Act::Release };
        let Some(board) = self.board() else { return };
        let ids: Vec<_> = board.group(own).filter(|r| r.state == RowState::Open).map(|r| r.id.clone()).collect();
        let ids = if own { self.data.todos.move_roots(&ids) } else { ids };
        for id in ids {
            self.board_act(&id, act);
        }
    }

    pub(in crate::state) fn ask_add(&mut self, workspace: String, scope: TodoScope, typed: String) {
        let command =
            TodoCommand::Add { parent: None, scope, title: typed.clone(), body: None, tags: Vec::new(), after: Vec::new(), claim: false };
        let ask = self.shared.ask_todo(&self.key, TodoDoneBy::default(), command);
        self.boards.asked.insert(ask, Asked::Add { workspace, typed });
    }

    /// A settled row's own Undo.
    pub fn board_undo(&mut self, id: &str) {
        let Some(row) = self.board_mut().and_then(|b| b.row_mut(id)) else { return };
        if let RowState::Settled { receipt: Some(receipt), .. } = &row.state {
            let receipt = receipt.clone();
            self.send_undo(receipt);
        }
    }

    /// ⌘Z: the window's last act on a todo.
    pub fn undo_todo(&mut self) {
        match self.shared.todo_undo(&self.key) {
            Some(receipt) => self.send_undo(receipt),
            None => self.board_says("Nothing to undo", false),
        }
    }

    fn send_undo(&mut self, receipt: UndoReceipt) {
        if self.boards.asked.values().any(|a| *a == Asked::Undo) {
            return;
        }
        let ask = self.shared.ask_todo(&self.key, TodoDoneBy::default(), TodoCommand::Undo(receipt));
        self.boards.asked.insert(ask, Asked::Undo);
    }

    pub(in crate::state) fn board_says(&mut self, says: impl Into<String>, failed: bool) {
        if let Some(board) = self.board_mut() {
            board.says = Some((says.into(), failed));
        }
    }

    pub fn open_board_row(&mut self, id: &str) {
        if let Some(board) = self.board_mut() {
            board.cursor = Some(id.to_owned());
            board.opened = if board.opened.as_deref() == Some(id) { None } else { Some(id.to_owned()) };
        }
    }

    pub fn show_whole(&mut self, own: bool) {
        if let Some(board) = self.board_mut() {
            board.whole[usize::from(!own)] = true;
        }
    }

    /// The store answered one of this window's asks.
    pub(in crate::state) fn todo_answered(&mut self, ask: u64, outcome: TodoOutcome) {
        let Some(asked) = self.boards.asked.remove(&ask) else { return };
        let was = self.board().map(Board::open);
        match asked {
            Asked::Row { id, act } => self.row_answered(&id, act, outcome),
            Asked::Add { workspace, typed } => self.quick_added(&workspace, typed, outcome),
            Asked::Undo => {
                match outcome {
                    TodoOutcome::Saved { skipped_claim: true, .. } => {
                        self.board_says("Undone. Its old claim could not be restored", false);
                    }
                    TodoOutcome::Saved { .. } => self.board_says("Undone", false),
                    TodoOutcome::UndoStale { id } => {
                        if let Some(row) = self.board_mut().and_then(|b| b.row_mut(&id))
                            && let RowState::Settled { receipt, .. } = &mut row.state
                        {
                            *receipt = None;
                        }
                        self.board_says("Can’t undo: that todo changed since", true);
                    }
                    TodoOutcome::Failed { error } => self.board_says(error, true),
                    TodoOutcome::Conflict { .. } | TodoOutcome::Attachment { .. } => {}
                }
                let doc = self.data.todos.clone();
                if let Some(board) = self.board_mut() {
                    board.follow(&doc);
                }
            }
        }
        if was != self.board().map(Board::open) {
            self.card_moved();
        }
    }

    fn row_answered(&mut self, id: &str, act: Act, outcome: TodoOutcome) {
        let doc = self.data.todos.clone();
        let Some(workspace) = self.board().map(|b| b.workspace.clone()) else { return };
        let still = doc.items.iter().any(|i| i.id == id && held_by(i, &workspace));
        let home = self.todo_home_name(&workspace);
        let refused = match outcome {
            TodoOutcome::Saved { receipt, .. } => {
                let how = match act {
                    Act::Tick => "done".to_owned(),
                    Act::Move => format!("moved to {home}"),
                    Act::Release => "released".to_owned(),
                    Act::Claim => "claimed".to_owned(),
                };
                if let Some(row) = self.board_mut().and_then(|b| b.row_mut(id)) {
                    let settled = RowState::Settled { how, done: act == Act::Tick, receipt };
                    row.state = if act == Act::Claim || still { RowState::Open } else { settled };
                }
                if let Some(board) = self.board_mut() {
                    board.says = None;
                }
                return;
            }
            TodoOutcome::Conflict { .. } => "That todo changed just now. Look again, then repeat it".to_owned(),
            TodoOutcome::Failed { error } => error,
            TodoOutcome::UndoStale { .. } | TodoOutcome::Attachment { .. } => return,
        };
        if let Some(row) = self.board_mut().and_then(|b| b.row_mut(id)) {
            row.state = RowState::Open;
        }
        if let Some(board) = self.board_mut() {
            board.follow(&doc);
        }
        self.board_says(refused, true);
    }

    /// The backlog changed: whether this window draws anything of it differently.
    pub(in crate::state) fn follow_todos(&mut self) -> bool {
        let shown = self.todos_open() || self.card_open();
        let doc = self.data.todos.clone();
        if let Some(board) = self.boards.board.as_mut().filter(|_| shown) {
            let was = board.open();
            board.follow(&doc);
            if was != board.open() {
                self.card_moved();
            }
        }
        self.recount_todos() || shown
    }

    /// Acts on the board's keys: X, C, M on its row and ⌘Z.
    pub(in crate::state) fn board_letter(&mut self, typed: &str, _tx: &mut Tx) -> bool {
        let Some(id) = self.board().and_then(|b| b.cursor.clone()) else { return false };
        let own = self.board().and_then(|b| b.row(&id)).is_some_and(|r| r.own);
        let popover = self.board().is_some_and(|b| b.on == On::Popover);
        let act = match typed.to_lowercase().as_str() {
            "x" => Act::Tick,
            "m" if own => Act::Move,
            "c" if popover => match self.todo(&id) {
                Some(item) if self.holds_claim(item) => Act::Release,
                _ => Act::Claim,
            },
            "c" if !own => Act::Release,
            _ => return false,
        };
        self.board_act(&id, act);
        true
    }
}
