//! One Todos window: its scope, tab and filters over the shared backlog, the list and the todo beside it, and what it
//! asked the store to change. Every write is one field of one todo, answered under its own ask; the store's snapshot,
//! which comes before the answer, is what the window draws.

mod acts;
mod drafts;
mod exit;
mod files;
mod keys;
mod list;
mod menu;
mod nest;
mod new;
mod picker;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ccm_domain::backend::ProjectsDoc;
use ccm_domain::backend::todos::{TodoCommand, TodoDoneBy, TodoItem, TodoOutcome, TodoScope, UndoReceipt};
use ccm_domain::{Command, MachineId, WindowKey};
use rune::{TextEdit, Tx, Waker};

use super::shared::{Named, Shared, TodoCatalog};
use super::{Leaving, Split};
use crate::list::todos::{Grouping, Tree, scope_name};
use crate::search::calendar::Day;
use crate::tokens::layout::{LIST, LIST_DEFAULT};
use crate::transcript::paths::{self, Target};
use crate::windows::TodosSeed;

pub use acts::Band;
pub use drafts::{Draft, Field, Theirs};
pub use exit::Exit;
pub use files::{Files, Shot};
pub use keys::{KEYS_TITLE, SEARCH, TODO_KEYS};
pub use list::{List, Stop};
pub use menu::{Action, Choice, Menu, MenuKind, Pick, When};
pub use new::{NEW_BODY, NEW_TITLE, NewTodo};
pub use picker::{Picker, Purpose};

use acts::Asked;
use drafts::Drafts;

/// An empty field, with the keyboard when `focused`.
fn field(focused: bool) -> TextEdit {
    let mut edit = TextEdit::default();
    edit.focused = focused;
    edit
}

pub struct TodosState {
    shared: Arc<Shared>,
    key: WindowKey,
    catalog: TodoCatalog,
    /// The backlog's parent links.
    tree: Tree,
    scope: TodoScope,
    done: bool,
    pub search: TextEdit,
    /// The search field is out, though nothing is typed in it.
    finding: bool,
    tags: BTreeSet<String>,
    when: When,
    pub list: List,
    /// The todo has the keyboard: alone in the window where one pane fits, else beside its list.
    drilled: bool,
    pub split: Split,
    drafts: Drafts,
    pub menu: Option<Menu>,
    pub picker: Option<Picker>,
    pub new: Option<NewTodo>,
    pub files: Files,
    /// What the last act did, until the next one.
    band: Option<Band>,
    /// What each of the window's receipts takes back, as the pill says it.
    offers: Vec<(UndoReceipt, Band)>,
    asks: BTreeMap<u64, Asked>,
    /// ⌘Z presses still to answer while one is out.
    undos: usize,
    /// What waits for a todo's other answers, as it goes out on the revision they leave.
    queued: Vec<(String, acts::Queued)>,
    /// Tags asked for and not stored yet, by todo.
    tagging: BTreeMap<String, acts::Tagging>,
    /// The scope the last new todo went to, which the next one from All starts on.
    filed: Option<TodoScope>,
    /// A todo the store said it made before a snapshot listed it.
    awaited: Option<String>,
    pub keys_open: bool,
    exit: Option<Exit>,
    /// What the drafts held up and nothing does any more.
    pub(crate) left: Option<Leaving>,
    /// An element to scroll to once it is laid out.
    reveal: Option<String>,
    wake: Option<Waker>,
    /// What a field's element edits once its surface closed.
    spare: TextEdit,
    /// How often this window drew, which tests hold unrelated changes to.
    pub redraws: Cell<u64>,
}

impl TodosState {
    pub(crate) fn new(shared: Arc<Shared>, key: WindowKey, seed: TodosSeed) -> TodosState {
        let mut state = TodosState {
            shared,
            key,
            catalog: TodoCatalog::default(),
            tree: Tree::default(),
            scope: seed.scope,
            done: seed.done,
            search: TextEdit::new(seed.search),
            finding: false,
            tags: seed.tags.into_iter().collect(),
            when: seed.when,
            list: List::at(seed.selected, seed.unfolded),
            drilled: seed.drilled,
            split: Split::new(LIST, seed.list_w.unwrap_or(LIST_DEFAULT)),
            drafts: Drafts::default(),
            menu: None,
            picker: None,
            new: None,
            files: Files::default(),
            band: None,
            offers: Vec::new(),
            asks: BTreeMap::new(),
            undos: 0,
            queued: Vec::new(),
            tagging: BTreeMap::new(),
            filed: None,
            awaited: None,
            keys_open: false,
            exit: None,
            left: None,
            reveal: None,
            wake: None,
            spare: TextEdit::default(),
            redraws: Cell::new(0),
        };
        state.follow();
        state
    }

    pub(crate) fn wake_with(&mut self, wake: Waker) {
        self.files.wake_with(wake.clone());
        self.wake = Some(wake);
    }

    /// Has `flush` run soon: what it does waits for no other reason to draw.
    fn poll_soon(&self) {
        if let Some(wake) = &self.wake {
            wake();
        }
    }

    pub(crate) fn seed(&self) -> TodosSeed {
        TodosSeed {
            scope: self.scope.clone(),
            done: self.done,
            search: self.search.text.clone(),
            tags: self.tags.iter().cloned().collect(),
            when: self.when,
            selected: self.selected_id().map(str::to_owned),
            drilled: self.drilled,
            list_w: Some(self.split.requested()),
            unfolded: self.unfolded(),
        }
    }

    pub fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    pub fn scope(&self) -> &TodoScope {
        &self.scope
    }

    pub fn done_tab(&self) -> bool {
        self.done
    }

    pub fn tag_filter(&self) -> &BTreeSet<String> {
        &self.tags
    }

    pub fn when(&self) -> When {
        self.when
    }

    pub fn drilled(&self) -> bool {
        self.drilled
    }

    pub fn band(&self) -> Option<&Band> {
        self.band.as_ref()
    }

    /// The search field stands over the list.
    pub fn searching(&self) -> bool {
        self.finding || !self.search.text.is_empty()
    }

    pub fn exit(&self) -> Option<&Exit> {
        self.exit.as_ref()
    }

    pub fn projects(&self) -> &ProjectsDoc {
        &self.catalog.projects
    }

    /// Why the backlog could not be read; what it last held stays drawn.
    pub fn read_error(&self) -> Option<&str> {
        self.catalog.doc.error.as_deref()
    }

    /// The backlog arrived at least once.
    pub fn loaded(&self) -> bool {
        self.catalog.revision() > 0
    }

    pub fn item(&self, id: &str) -> Option<&TodoItem> {
        self.catalog.doc.items.iter().find(|i| i.id == id)
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub fn session(&self, id: &str) -> Option<&Named> {
        self.catalog.sessions.get(id)
    }

    pub fn sessions_listed(&self) -> bool {
        self.catalog.sessions_listed()
    }

    pub fn window_title(&self) -> String {
        format!("Todos — {}", scope_name(&self.scope, self.projects()))
    }

    pub fn now_ms(&self) -> i64 {
        self.shared.now_ms()
    }

    /// The wall clock's minutes ahead of UTC at `at_ms`.
    pub fn offset(&self, at_ms: i64) -> i32 {
        self.shared.backend().utc_offset_min(at_ms)
    }

    pub fn today(&self) -> Option<Day> {
        crate::list::todos::day_of(self.now_ms(), &|at| self.offset(at))
    }

    fn grouped<R>(&self, read: impl FnOnce(&Grouping<'_>) -> R) -> R {
        let offset = |at| self.offset(at);
        read(&Grouping { projects: self.projects(), scope: &self.scope, dated: self.done, today: self.today(), offset: &offset })
    }

    /// How many top-level todos of the scope are open or have an open sub-todo, whatever the filters hide.
    pub fn open_count(&self) -> usize {
        let open = |i: &&TodoItem| i.done_at_ms.is_none() && i.in_scope(&self.scope, self.projects()) && !self.list.is_gone(&i.id);
        self.tree.roots(self.catalog.doc.items.iter().filter(open).map(|i| i.id.as_str())).len()
    }

    /// Takes what the shared catalog holds now; true when the window draws anything differently.
    pub(crate) fn follow(&mut self) -> bool {
        let was = self.catalog.revision();
        let first = was == 0;
        let unread = self.projects().spaces.is_empty();
        if !self.catalog.refresh(&self.shared) {
            return false;
        }
        if self.catalog.revision() != was || first {
            self.tree = Tree::of(&self.catalog.doc.items);
            self.follow_drafts();
            self.follow_tagging();
        }
        // Repo groups need the registry, so an order laid before it was read is no order to keep.
        let read = unread && !self.projects().spaces.is_empty();
        if self.catalog.revision() > 0 && (first || read) {
            self.resort();
        } else {
            self.follow_list();
        }
        if let Some(id) = self.awaited.take_if(|id| self.catalog.doc.items.iter().any(|i| i.id == *id)) {
            self.select_listed(&id);
        }
        // A picker opened before the registry was read finds its row once it is.
        if read {
            self.seat_picker();
        }
        true
    }

    /// Per frame: files read and pictures decoded since, the scroll asked for, and a close the drafts held up.
    pub(crate) fn flush(&mut self, tx: &mut Tx) -> bool {
        let mut changed = self.take_files();
        if let Some(key) = self.reveal.take().or_else(|| self.picker_reveal()) {
            tx.scroll_into_view(key);
        }
        changed |= self.settle_leaving();
        changed
    }

    /// Sends `command` for the user at this window.
    fn ask(&mut self, command: TodoCommand, what: Asked) -> u64 {
        self.ask_as(TodoDoneBy::default(), command, what)
    }

    fn ask_as(&mut self, actor: TodoDoneBy, command: TodoCommand, what: Asked) -> u64 {
        let ask = self.shared.ask_todo(&self.key, actor, command);
        self.asks.insert(ask, what);
        ask
    }

    pub(crate) fn answered(&mut self, ask: u64, outcome: TodoOutcome) {
        if let Some(what) = self.asks.remove(&ask) {
            let about = what.about().map(str::to_owned);
            self.take_answer(ask, what, outcome);
            if let Some(id) = about {
                self.run_queued(&id);
            }
        }
    }

    // --- Scope, tab and filters. Each sorts the list afresh.

    pub fn set_scope(&mut self, scope: TodoScope) {
        if self.scope != scope {
            self.scope = scope;
            self.refiltered();
        }
    }

    /// ⌘1 and ⌘2.
    pub fn show_tab(&mut self, done: bool) {
        self.leave_fields();
        self.drilled = false;
        if self.done != done {
            self.done = done;
            self.refiltered();
        }
    }

    pub fn toggle_tag(&mut self, tag: &str) {
        if !self.tags.remove(tag) {
            self.tags.insert(tag.to_owned());
        }
        self.refiltered();
    }

    pub fn clear_tags(&mut self) {
        self.tags.clear();
        self.refiltered();
    }

    pub fn set_when(&mut self, when: When) {
        self.when = when;
        self.refiltered();
    }

    /// The open menu's, picker's and dialog's fields, for their elements; one that closed
    /// under a key, or was sent, edits nothing.
    pub fn menu_query(&mut self) -> &mut TextEdit {
        self.menu.as_mut().map_or(&mut self.spare, |m| &mut m.query)
    }

    pub fn picker_query(&mut self) -> &mut TextEdit {
        self.picker.as_mut().map_or(&mut self.spare, |p| &mut p.query)
    }

    pub fn new_field(&mut self, title: bool) -> &mut TextEdit {
        self.new.as_mut().filter(|n| !n.saving()).map_or(&mut self.spare, |n| if title { &mut n.title } else { &mut n.body })
    }

    /// Return in the note's field or a sub-todo's.
    pub fn add(&mut self, field: Field) {
        if let Some(id) = self.selected_id().map(str::to_owned) {
            self.save(&id, field);
        }
    }

    /// Drops what was typed for a todo that is gone.
    pub fn drop_lost(&mut self) {
        if let Some(id) = self.selected_id().map(str::to_owned) {
            self.drafts.forget(&id);
        }
        self.follow_list();
    }

    /// Leaves the new todo's file at `at` out.
    pub fn leave_out(&mut self, at: usize) {
        if let Some(new) = self.new.as_mut().filter(|n| !n.saving() && at < n.files.len()) {
            new.files.remove(at);
        }
    }

    /// A press on a link or a file's name in a todo's text: a page opens in the browser, a file in Zed.
    pub fn open_link(&mut self, url: &str, tx: &mut Tx) {
        let folder = self.selected().and_then(|i| self.folder_of(i));
        match paths::target(url, folder.as_deref(), self.shared.home()) {
            Some(Target::Web(url)) => drop(tx.open_url(&url)),
            Some(Target::File(path)) => {
                let line = paths::line_in(url).map(|l| format!(":{l}")).unwrap_or_default();
                let dir = format!("{}{line}", path.display());
                self.shared.send_on(&MachineId::Local, Command::OpenInZed { dir });
            }
            None => self.say_failed(format!("Can’t open {url}")),
        }
    }

    pub fn search_changed(&mut self) {
        self.refiltered();
    }

    /// The search field lost the keyboard: with nothing in it, it goes.
    pub fn search_left(&mut self) {
        self.finding = false;
    }

    /// The magnifier: the search field, or with it out the whole list again.
    pub fn toggle_search(&mut self) {
        if self.searching() { self.clear_search() } else { self.find() }
    }

    fn refiltered(&mut self) {
        self.leave_fields();
        self.list.leave();
        self.drilled = false;
        self.resort();
    }

    /// The root's layout: only a new width runs the view.
    pub fn window_at(&mut self, [_, _, w, h]: [f32; 4], tx: &mut Tx) {
        self.files.window_at(w, h);
        if !self.split.window_at(w) {
            tx.live_only();
        }
    }
}
