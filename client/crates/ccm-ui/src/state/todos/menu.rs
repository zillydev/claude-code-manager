//! The window's small menus: the tag and time filters, the todo's own tags, its blockers, who may claim it, and every
//! action on it with its key (⌘K). Each lists choices for what the window holds now; typing narrows the searchable ones.

use ccm_domain::backend::todos::TodoItem;
use rune::{Key, KeyEvent, TextEdit, Tx};
use serde::{Deserialize, Serialize};

use super::acts::tag_of;
use super::drafts::Field;
use super::picker::{Purpose, tag_counts};
use super::{TodosState, field};
use crate::list::time::DAY_MS;
use crate::list::todos::midnight;
use crate::search::calendar::{Day, Month};
use crate::state::keys::chord;
use crate::state::menus::item_key;

/// When a todo on the Done tab was finished.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    #[default]
    Any,
    Week,
    Month,
    /// Whole local days, both ends in.
    Between(Day, Day),
}

impl When {
    pub fn label(self) -> String {
        let short = |d: Day| format!("{} {}", crate::search::calendar::month_short(d.month), d.day);
        match self {
            When::Any => "Any time".to_owned(),
            When::Week => "Last 7 days".to_owned(),
            When::Month => "Last 30 days".to_owned(),
            When::Between(from, to) if from == to => short(from),
            When::Between(from, to) => format!("{} – {}", short(from), short(to)),
        }
    }

    /// The moments it admits: from the first, up to but not at the second.
    pub(super) fn span(self, now_ms: i64, offset: &dyn Fn(i64) -> i32) -> (Option<i64>, Option<i64>) {
        match self {
            When::Any => (None, None),
            When::Week => (Some(now_ms - 7 * DAY_MS), None),
            When::Month => (Some(now_ms - 30 * DAY_MS), None),
            When::Between(from, to) => (Some(midnight(from, offset)), to.after().map(|d| midnight(d, offset))),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    TagFilter,
    When,
    /// The selected todo's tags.
    Tags,
    /// The new todo's.
    NewTags,
    Blocker,
    Claim,
    /// What the selected todo goes under.
    Parent,
    Actions,
}

impl MenuKind {
    /// The element it hangs under.
    pub fn anchor(self) -> &'static str {
        match self {
            MenuKind::TagFilter => "todos-tags",
            MenuKind::When => "todos-when",
            MenuKind::Tags => "todo-tags",
            MenuKind::NewTags => "new-tags",
            MenuKind::Blocker => "todo-blocked",
            MenuKind::Claim => "todo-claim",
            MenuKind::Parent | MenuKind::Actions => "todo-more",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MenuKind::TagFilter => "Filter by tag",
            MenuKind::When => "Finished",
            MenuKind::Tags | MenuKind::NewTags => "Tags",
            MenuKind::Blocker => "Waits for",
            MenuKind::Claim => "Claim for",
            MenuKind::Parent => "Move under",
            MenuKind::Actions => "Actions",
        }
    }

    /// The search field's placeholder, for a menu with one.
    pub fn search(self) -> Option<&'static str> {
        match self {
            MenuKind::TagFilter => Some("Filter tags…"),
            MenuKind::Tags | MenuKind::NewTags => Some("Find or add a tag…"),
            MenuKind::Blocker | MenuKind::Parent => Some("Find a todo by title or id…"),
            MenuKind::Claim => Some("Find a workspace…"),
            MenuKind::Actions => Some("Find an action…"),
            MenuKind::When => None,
        }
    }

    /// It takes several picks before it closes.
    fn stays(self) -> bool {
        matches!(self, MenuKind::TagFilter | MenuKind::Tags | MenuKind::NewTags)
    }
}

#[derive(Clone, Debug)]
pub struct Menu {
    pub kind: MenuKind,
    pub query: TextEdit,
    pub cursor: usize,
    /// The range's calendar, on the month it shows, and the range's first day once pressed.
    pub month: Option<Month>,
    pub from: Option<Day>,
}

/// What a choice does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Tag(String),
    ClearTags,
    When(When),
    Range,
    Block(String),
    Claim(String),
    Under(String),
    Do(Action),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Finish,
    Title,
    Note,
    Sub,
    Claim,
    Tags,
    Blocker,
    Move,
    Under,
    TopLevel,
    Attach,
    CopyId,
    CopyMarkdown,
    Undo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    pub detail: Option<String>,
    pub checked: bool,
    /// Drawn with its tag's swatch.
    pub tag: bool,
    pub pick: Pick,
}

impl Choice {
    pub(super) fn new(label: impl Into<String>, pick: Pick) -> Choice {
        Choice { label: label.into(), detail: None, checked: false, tag: false, pick }
    }
}

/// The most todos the blocker and parent menus list.
const TODOS_LISTED: usize = 40;

impl TodosState {
    pub fn open_menu(&mut self, kind: MenuKind) {
        if kind == MenuKind::NewTags && self.adding() {
            return;
        }
        let on_todo = !matches!(kind, MenuKind::TagFilter | MenuKind::When | MenuKind::NewTags);
        if on_todo {
            if self.selected().is_none() {
                return;
            }
            // It hangs from the todo, which a narrow window shows only alone.
            self.drilled = true;
        }
        self.close_menus();
        let query = field(kind.search().is_some());
        self.menu = Some(Menu { kind, query, cursor: 0, month: None, from: None });
    }

    pub fn close_menus(&mut self) {
        self.menu = None;
        self.picker = None;
    }

    pub fn menu_typed(&mut self) {
        if let Some(menu) = &mut self.menu {
            menu.cursor = 0;
        }
    }

    pub fn choices(&self) -> Vec<Choice> {
        let Some(menu) = &self.menu else { return Vec::new() };
        let query = menu.query.text.trim().to_lowercase();
        let found = |c: &Choice| {
            let detail = c.detail.as_deref().unwrap_or_default();
            query.trim_start_matches('#').is_empty()
                || format!("{} {detail}", c.label).to_lowercase().contains(query.trim_start_matches('#'))
        };
        let mut choices: Vec<Choice> = match menu.kind {
            MenuKind::TagFilter => self.filter_choices(),
            MenuKind::When => self.when_choices(),
            MenuKind::Tags => self.selected().map(|i| self.tag_choices(&self.tags_of(i))).unwrap_or_default(),
            MenuKind::NewTags => self.new.as_ref().map(|n| self.tag_choices(&n.tags)).unwrap_or_default(),
            MenuKind::Blocker => self.blocker_choices(),
            MenuKind::Claim => self.claim_choices(),
            MenuKind::Parent => self.parent_choices(),
            MenuKind::Actions => self.action_choices(),
        };
        choices.retain(found);
        if matches!(menu.kind, MenuKind::Blocker | MenuKind::Parent) {
            choices.truncate(TODOS_LISTED);
        }
        let new =
            tag_of(&query).filter(|t| matches!(menu.kind, MenuKind::Tags | MenuKind::NewTags) && !choices.iter().any(|c| c.label == *t));
        choices.extend(new.map(|t| Choice { detail: Some("new tag".to_owned()), tag: true, ..Choice::new(t.clone(), Pick::Tag(t)) }));
        choices
    }

    fn filter_choices(&self) -> Vec<Choice> {
        let here = |i: &&TodoItem| i.done_at_ms.is_some() == self.done && i.in_scope(&self.scope, self.projects());
        let counts = tag_counts(self.catalog.doc.items.iter().filter(here));
        // A picked tag nothing here carries is still there to unpick.
        let lost = self.tags.iter().filter(|t| !counts.iter().any(|(c, _)| c == *t)).map(|t| (t.clone(), 0)).collect::<Vec<_>>();
        let tag = |(t, n): (String, usize)| Choice {
            detail: Some(n.to_string()),
            checked: self.tags.contains(&t),
            tag: true,
            ..Choice::new(t.clone(), Pick::Tag(t))
        };
        let clear = (!self.tags.is_empty()).then(|| Choice::new("Clear the tag filter", Pick::ClearTags));
        clear.into_iter().chain(counts.into_iter().chain(lost).map(tag)).collect()
    }

    fn when_choices(&self) -> Vec<Choice> {
        let fixed = [When::Any, When::Week, When::Month];
        let range = matches!(self.when, When::Between(..));
        let choices = fixed.into_iter().map(|w| Choice { checked: self.when == w, ..Choice::new(w.label(), Pick::When(w)) });
        let detail = range.then(|| self.when.label());
        choices.chain([Choice { checked: range, detail, ..Choice::new("Between two days…", Pick::Range) }]).collect()
    }

    fn tag_choices(&self, on: &[String]) -> Vec<Choice> {
        let mut known: Vec<String> = on.to_vec();
        known.extend(tag_counts(self.catalog.doc.items.iter()).into_iter().map(|(t, _)| t).filter(|t| !on.contains(t)));
        known.into_iter().map(|t| Choice { checked: on.contains(&t), tag: true, ..Choice::new(t.clone(), Pick::Tag(t)) }).collect()
    }

    fn blocker_choices(&self) -> Vec<Choice> {
        let Some(item) = self.selected() else { return Vec::new() };
        let mut open: Vec<&TodoItem> = self.catalog.doc.items.iter().filter(|i| i.done_at_ms.is_none()).collect();
        open.retain(|i| i.id != item.id && !item.blocked_by.contains(&i.id) && i.space == item.space);
        // The todos beside it come first.
        open.sort_by_key(|i| (i.repo != item.repo || i.workspace != item.workspace, std::cmp::Reverse(i.updated_at_ms)));
        open.into_iter().map(|i| Choice { detail: Some(i.id.clone()), ..Choice::new(i.title.clone(), Pick::Block(i.id.clone())) }).collect()
    }

    /// The active workspaces that may take it: a repo's todo, those on that repo; a space's, any of the space.
    fn claim_choices(&self) -> Vec<Choice> {
        let Some(item) = self.selected().filter(|i| i.workspace.is_none()) else { return Vec::new() };
        let projects = self.projects();
        let takes = |w: &&ccm_domain::backend::projects::WorkspaceRecord| {
            let on_repo = |repo: &String| w.linked_repo.as_ref() == Some(repo) || w.repos.iter().any(|r| r.repo == *repo);
            w.archived_at_ms.is_none() && w.space == item.space && item.repo.as_ref().is_none_or(on_repo)
        };
        let mut workspaces: Vec<_> = projects.workspaces.iter().filter(takes).collect();
        workspaces.sort_by_key(|w| std::cmp::Reverse(w.created_at_ms));
        let repo = |w: &ccm_domain::backend::projects::WorkspaceRecord| projects.repo_of(w).map(|r| r.name.clone());
        workspaces.into_iter().map(|w| Choice { detail: repo(w), ..Choice::new(w.shown_name(), Pick::Claim(w.id.clone())) }).collect()
    }

    fn action_choices(&self) -> Vec<Choice> {
        let Some(item) = self.selected() else { return Vec::new() };
        let open = item.done_at_ms.is_none();
        let act = |label: &str, key: &str, action| Choice { detail: Some(key.to_owned()), ..Choice::new(label, Pick::Do(action)) };
        let mut all = vec![act(if open { "Mark done" } else { "Reopen" }, "X", Action::Finish)];
        if open {
            all.push(act("Edit title", "E", Action::Title));
        }
        all.push(act("Add a note", "A", Action::Note));
        all.push(act("Add a sub-todo", "S", Action::Sub));
        all.push(act("Tags…", "T", Action::Tags));
        if open {
            if item.claimed_by.is_some() {
                all.push(act("Release", "C", Action::Claim));
            } else if item.workspace.is_none() {
                all.push(act("Claim for…", "C", Action::Claim));
            }
            all.push(act("Add a blocker…", "B", Action::Blocker));
            all.push(act("Move to…", "M", Action::Move));
        }
        all.push(act("Move under todo…", "", Action::Under));
        if self.parent_of(item).is_some() {
            all.push(act("Make top-level", "", Action::TopLevel));
        }
        all.push(act("Attach files…", "", Action::Attach));
        all.push(act("Copy ID", "", Action::CopyId));
        all.push(act("Copy as Markdown", "", Action::CopyMarkdown));
        if self.can_undo() {
            all.push(act("Undo the last change", "⌘Z", Action::Undo));
        }
        all
    }

    pub fn take_choice(&mut self, pick: &Pick, tx: &mut Tx) {
        let Some(kind) = self.menu.as_ref().map(|m| m.kind) else { return };
        if *pick == Pick::Range {
            let month = self.today().map(Month::of);
            if let Some(menu) = &mut self.menu {
                menu.month = month;
            }
            return;
        }
        if kind.stays() {
            if let Some(menu) = &mut self.menu {
                menu.query.clear();
                menu.query.focused = true;
            }
        } else {
            self.menu = None;
        }
        match pick {
            Pick::Tag(tag) => match kind {
                MenuKind::TagFilter => self.toggle_tag(tag),
                MenuKind::NewTags => {
                    if let Some(new) = &mut self.new {
                        match new.tags.iter().position(|t| t == tag) {
                            Some(at) => drop(new.tags.remove(at)),
                            None => new.tags.push(tag.clone()),
                        }
                    }
                }
                _ => {
                    if let Some(id) = self.selected_id().map(str::to_owned) {
                        self.toggle_tag_on(&id, tag);
                    }
                }
            },
            Pick::ClearTags => self.clear_tags(),
            Pick::When(when) => self.set_when(*when),
            Pick::Range => {}
            Pick::Block(id) => self.block_on(id),
            Pick::Claim(workspace) => self.claim_for(workspace),
            Pick::Under(parent) => self.reparent(Some(parent)),
            Pick::Do(action) => self.run(*action, tx),
        }
    }

    pub fn run(&mut self, action: Action, tx: &mut Tx) {
        match action {
            Action::Finish => {
                if let Some(id) = self.selected_id().map(str::to_owned) {
                    self.finish(&id);
                }
            }
            Action::Title => self.edit(Field::Title),
            Action::Note => self.edit(Field::Note),
            Action::Sub => self.edit(Field::Sub),
            Action::Claim => self.claim_key(),
            Action::Tags => self.open_menu(MenuKind::Tags),
            Action::Blocker | Action::Move if self.selected().is_some_and(|i| i.done_at_ms.is_some()) => {
                self.say_failed("Reopen it before changing it");
            }
            Action::Blocker => self.open_menu(MenuKind::Blocker),
            Action::Move => {
                if let Some(id) = self.selected_id().map(str::to_owned) {
                    self.drilled = true;
                    self.open_picker(Purpose::Move(id));
                }
            }
            Action::Under => self.open_menu(MenuKind::Parent),
            Action::TopLevel => self.reparent(None),
            Action::Attach => self.pick_files(tx),
            Action::CopyId => self.copy_id(tx),
            Action::CopyMarkdown => self.copy_markdown(tx),
            Action::Undo => self.undo(),
        }
    }

    // --- The range's calendar.

    pub fn step_month(&mut self, by: Option<bool>) {
        let today = self.today().map(Month::of);
        if let Some(menu) = &mut self.menu {
            menu.month = match by {
                Some(true) => menu.month.map(Month::next),
                Some(false) => menu.month.map(Month::prev),
                None => today,
            };
        }
    }

    /// The first day pressed starts the range, the second ends it, in either order.
    pub fn pick_day(&mut self, day: Day) {
        let Some(menu) = &mut self.menu else { return };
        match menu.from.take() {
            None => menu.from = Some(day),
            Some(from) => {
                self.menu = None;
                self.set_when(When::Between(from.min(day), from.max(day)));
            }
        }
    }

    pub(super) fn menu_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let choices = self.choices();
        let Some(menu) = &mut self.menu else { return false };
        if menu.kind == MenuKind::Actions && chord(ev, tx.key_base()) == Some('k') {
            self.menu = None;
            return true;
        }
        if ev.mods.cmd || ev.mods.alt || ev.mods.ctrl {
            return false;
        }
        match &ev.key {
            Key::Escape if menu.month.take().is_some() => menu.from = None,
            Key::Escape => self.menu = None,
            Key::Down | Key::Up if menu.month.is_none() => {
                let last = choices.len().saturating_sub(1);
                menu.cursor = if matches!(ev.key, Key::Down) { (menu.cursor + 1).min(last) } else { menu.cursor.saturating_sub(1) };
                tx.scroll_into_view(item_key(menu.cursor));
            }
            Key::Enter if menu.month.is_none() => {
                if let Some(choice) = choices.get(menu.cursor) {
                    self.take_choice(&choice.pick, tx);
                }
            }
            _ => return false,
        }
        true
    }
}
