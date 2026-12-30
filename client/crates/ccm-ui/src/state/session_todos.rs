//! The session header's Todos popover (⇧⌘T): the workspace's todos on a board, and a field that adds one to it or to its
//! repo. A session in a repo's main copy has no board, so its button opens a Todos window on that repo.

use ccm_domain::MachineId;
use ccm_domain::backend::projects::Place;
use ccm_domain::backend::todos::{TodoOutcome, TodoScope};
use rune::{Key, KeyEvent, TextEdit, Tx};

use super::board::{On, open_in};
use super::{State, Surface, keys};
use crate::windows::{WindowSpawn, scope_at, spawn};

pub const TODOS_POPOVER: &str = "todos-popover";
pub const TODOS_BUTTON: &str = "header-todos";
pub const QUICK_ADD: &str = "todos-quick-add";

/// The todos the header's button stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TodosAt {
    /// The session's workspace, by id.
    Workspace(String),
    /// A main copy's repo, or everything for a folder in no space.
    Window(TodoScope),
    /// Another machine's session: todos are kept on this Mac.
    Remote,
}

impl State {
    /// Where the shown session's todos are.
    pub fn todos_at(&self) -> Option<TodosAt> {
        let row = self.active()?;
        if row.machine != MachineId::Local {
            return Some(TodosAt::Remote);
        }
        if let Place::Workspace(w) = self.place_of(row) {
            return Some(TodosAt::Workspace(w.id.clone()));
        }
        Some(TodosAt::Window(self.session_scope().unwrap_or_default()))
    }

    /// The repo the shown session, or the one being started, works on, else its workspace or space.
    pub(crate) fn session_scope(&self) -> Option<TodoScope> {
        let cwd = match self.active() {
            Some(row) => row.cwd.as_deref().filter(|_| row.machine == MachineId::Local),
            None => self.fresh_session().filter(|_| self.active_machine() == MachineId::Local),
        };
        scope_at(&self.data.projects, cwd?)
    }

    /// The button's count: the todos open in or claimed by the session's workspace.
    pub fn todo_count(&self) -> usize {
        self.boards.here.as_ref().map_or(0, |(_, n)| *n)
    }

    /// Counts them again; true when the button says something else.
    pub(in crate::state) fn recount_todos(&mut self) -> bool {
        let here = match self.todos_at() {
            Some(TodosAt::Workspace(id)) => {
                let open = open_in(&self.data.todos, &id);
                Some((id, open))
            }
            _ => None,
        };
        let changed = self.boards.here != here;
        self.boards.here = here;
        changed
    }

    pub fn todos_open(&self) -> bool {
        self.overlays.is_open(&Surface::Todos)
    }

    /// ⇧⌘T and the header's button. False under a dialog or the keys sheet, and where the session has none.
    pub fn toggle_todos(&mut self, _tx: &mut Tx) -> bool {
        if self.todos_open() {
            self.overlays.close_surface(&Surface::Todos);
            return true;
        }
        if self.chat.keys_open || self.overlays.layers().iter().any(|l| !l.surface.is_menu()) {
            return false;
        }
        match self.todos_at() {
            Some(TodosAt::Workspace(id)) => {
                self.close_menu();
                self.open_board(On::Popover, &id, &[]);
                self.boards.to_repo = false;
                self.boards.quick.entry(id).or_default().focused = true;
                self.overlays.open(Surface::Todos);
            }
            Some(TodosAt::Window(scope)) => drop(spawn(&self.shared, WindowSpawn::todos(scope, None))),
            Some(TodosAt::Remote) | None => return false,
        }
        true
    }

    /// `Open Todos window ↗`: always a new one, on this Space, on the workspace and at `selected`.
    pub fn open_todos_window(&mut self, selected: Option<String>) {
        let Some(workspace) = self.board().map(|b| b.workspace.clone()) else { return };
        self.overlays.close_surface(&Surface::Todos);
        spawn(&self.shared, WindowSpawn::todos(TodoScope::Workspace(workspace), selected));
    }

    /// The quick add's field.
    pub fn quick_add(&self) -> Option<&TextEdit> {
        self.boards.quick.get(&self.board()?.workspace)
    }

    pub fn quick_add_mut(&mut self) -> &mut TextEdit {
        let workspace = self.board().map(|b| b.workspace.clone()).unwrap_or_default();
        self.boards.quick.get_mut(&workspace).unwrap_or(&mut self.boards.spare)
    }

    /// The name of the repo the quick add can go to instead.
    pub fn quick_repo(&self) -> Option<String> {
        let workspace = &self.board()?.workspace;
        matches!(self.todo_home(workspace)?, TodoScope::Repo(_)).then(|| self.todo_home_name(workspace))
    }

    pub fn quick_to_repo(&self) -> bool {
        self.boards.to_repo && self.quick_repo().is_some()
    }

    pub fn switch_quick(&mut self) {
        if self.quick_repo().is_some() {
            self.boards.to_repo ^= true;
        }
        self.quick_add_mut().focused = true;
    }

    /// Return in the field: it empties at once and keeps the keyboard.
    pub fn file_quick(&mut self) {
        let Some(workspace) = self.board().map(|b| b.workspace.clone()) else { return };
        let typed = self.quick_add_mut().text.trim().to_owned();
        if typed.is_empty() {
            return;
        }
        let repo = self.todo_home(&workspace).filter(|_| self.quick_to_repo());
        self.quick_add_mut().clear();
        self.ask_add(workspace.clone(), repo.unwrap_or(TodoScope::Workspace(workspace)), typed);
    }

    /// A refused add goes back in its field, ahead of what was typed since.
    pub(in crate::state) fn quick_added(&mut self, workspace: &str, typed: String, outcome: TodoOutcome) {
        match outcome {
            TodoOutcome::Saved { id, .. } => {
                // One filed to the repo is not this workspace's, so nothing here would show it.
                let away = self.todo(&id).is_some_and(|i| i.workspace.is_none());
                let home = self.todo_home_name(workspace);
                let says = away.then(|| (format!("Added to {home}"), false));
                if let Some(board) = self.board_mut() {
                    board.says = says;
                }
            }
            TodoOutcome::Failed { error } => {
                let field = self.boards.quick.entry(workspace.to_owned()).or_default();
                let since = field.text.trim().to_owned();
                field.replace_text(if since.is_empty() { typed } else { format!("{typed} {since}") });
                self.board_says(error, true);
            }
            _ => {}
        }
    }
}

/// The popover's `on_key_preview`: the field takes typing, ⇥ and ↓; off it, ↑/↓ walk the rows and the letters a Todos
/// window has act on the row.
pub fn on_todos_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let bare = !(ev.mods.cmd || ev.mods.alt || ev.mods.ctrl);
    let typing = tx.focused() == Some(QUICK_ADD);
    let on_surface = tx.focused() == Some(TODOS_POPOVER);
    if !typing && keys::chord(ev, tx.key_base()) == Some('z') && !ev.mods.shift {
        s.undo_todo();
        return true;
    }
    if !bare {
        return keys::on_preview(s, ev, tx);
    }
    let rows: Vec<String> = s.board().map(|b| b.rows.iter().map(|r| r.id.clone()).collect()).unwrap_or_default();
    match &ev.key {
        Key::Tab if typing && !ev.mods.shift => s.switch_quick(),
        Key::Down | Key::Up if !typing || matches!(ev.key, Key::Down) => {
            let to = s.board_mut().and_then(|b| b.step(matches!(ev.key, Key::Down), &rows));
            match to {
                Some(id) => {
                    tx.focus(TODOS_POPOVER, false);
                    tx.scroll_into_view(row_key(&id));
                }
                None => s.quick_add_mut().focused = true,
            }
        }
        Key::Enter if on_surface => {
            if let Some(id) = s.board().and_then(|b| b.cursor.clone()) {
                s.open_board_row(&id);
            }
        }
        Key::Text(t) if !typing && s.board_letter(t, tx) => {}
        _ => return keys::on_preview(s, ev, tx),
    }
    true
}

/// A board row's element.
pub fn row_key(id: &str) -> String {
    format!("board:{id}")
}
