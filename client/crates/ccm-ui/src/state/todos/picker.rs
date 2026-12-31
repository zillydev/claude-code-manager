//! The scope picker (⌘P): the Session window's project selector counting todos. It picks what the window lists, and
//! where a todo is moved or a new one filed.

use std::collections::BTreeMap;

use ccm_domain::backend::todos::{TodoItem, TodoScope};
use ccm_domain::pick::ProjectPick;
use rune::{Key, KeyEvent, TextEdit, Tx};

use super::{TodosState, field};
use crate::list::registry::{Counts, Folds, PickerRow, RowKind, Scope, Tallies, Tally, picker_rows};
use crate::list::todos::home_of;
use crate::state::keys::chord;
use crate::state::menus::item_key;

/// What a pick is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// The window's own scope.
    View,
    /// Where the todo so named goes.
    Move(String),
    /// Where the new todo goes.
    File,
}

#[derive(Clone, Debug)]
pub struct Picker {
    pub purpose: Purpose,
    pub query: TextEdit,
    /// The space its pill browses.
    pub space: Option<String>,
    pub archived: bool,
    pub cursor: usize,
    folds: Folds,
    /// What it opened on, whose repo stays unfolded round it.
    origin: Option<ProjectPick>,
    /// The list scrolls to the cursor.
    follow: bool,
}

fn pick_of(scope: &TodoScope) -> Option<ProjectPick> {
    match scope {
        TodoScope::All => None,
        TodoScope::Space(space) => Some(ProjectPick::Space(space.clone())),
        TodoScope::Repo(id) | TodoScope::Workspace(id) => Some(ProjectPick::Project(id.clone())),
    }
}

impl TodosState {
    pub fn open_picker(&mut self, purpose: Purpose) {
        if purpose == Purpose::File && self.adding() {
            return;
        }
        let on = match &purpose {
            Purpose::View => self.scope.clone(),
            Purpose::Move(id) => self.item(id).map(home_of).unwrap_or_default(),
            Purpose::File => self.new.as_ref().map(|n| n.scope.clone()).unwrap_or_default(),
        };
        self.close_menus();
        self.picker = Some(Picker {
            purpose,
            query: field(true),
            space: None,
            archived: false,
            cursor: 0,
            folds: Folds::default(),
            origin: pick_of(&on),
            follow: true,
        });
        self.seat_picker();
        self.poll_soon();
    }

    /// The cursor goes to what the picker opened on, once the registry lists it.
    pub(super) fn seat_picker(&mut self) {
        let rows = self.picker_rows();
        let Some(picker) = &mut self.picker else { return };
        let on = rows.iter().position(|r| r.pick == picker.origin && !r.kind.only_folds());
        picker.cursor = on.unwrap_or_default();
        picker.follow = true;
    }

    fn tallies(&self) -> Tallies {
        let mut tallies = Tallies::default();
        let one = |tally: &mut Tally| tally.sessions += 1;
        let items = &self.catalog.doc.items;
        let roots = self.tree.roots(items.iter().filter(|i| i.done_at_ms.is_none()).map(|i| i.id.as_str()));
        // Done lists each finished todo by its day, sub-todos too.
        let counted = |i: &&TodoItem| if self.done { i.done_at_ms.is_some() } else { roots.contains(i.id.as_str()) };
        for item in items.iter().filter(counted) {
            tallies.all += 1;
            match (&item.workspace, &item.repo) {
                (Some(id), _) => one(tallies.workspaces.entry(id.clone()).or_default()),
                (None, Some(id)) => one(tallies.repos.entry(id.clone()).or_default()),
                (None, None) => *tallies.spaces.entry(item.space.clone()).or_default() += 1,
            }
        }
        tallies
    }

    pub fn picker_rows(&self) -> Vec<PickerRow> {
        let Some(picker) = &self.picker else { return Vec::new() };
        let query = picker.query.text.trim().to_lowercase();
        let scope = Scope {
            space: picker.space.as_deref(),
            query: &query,
            archived: picker.archived,
            picked: picker.origin.as_ref(),
            folds: &picker.folds,
            places: &Default::default(),
            now_ms: self.now_ms(),
            counts: Counts::Todos,
        };
        let mut rows = picker_rows(self.projects(), &self.tallies(), scope);
        // A todo lives in one place, and an archived one takes no more.
        if picker.purpose != Purpose::View {
            rows.retain(|r| r.kind != RowKind::Matches && !r.archived && (r.kind != RowKind::All || r.pick.is_some()));
        }
        let current = match &picker.purpose {
            Purpose::View => pick_of(&self.scope),
            _ => picker.origin.clone(),
        };
        for row in &mut rows {
            row.checked = row.pick == current && !row.kind.only_folds();
        }
        rows
    }

    fn scope_of(&self, pick: Option<&ProjectPick>) -> Option<TodoScope> {
        match pick {
            None => Some(TodoScope::All),
            Some(ProjectPick::Space(space)) => Some(TodoScope::Space(space.clone())),
            Some(ProjectPick::Project(id)) if self.projects().workspace(id).is_some() => Some(TodoScope::Workspace(id.clone())),
            Some(ProjectPick::Project(id)) => Some(TodoScope::Repo(id.clone())),
            Some(_) => None,
        }
    }

    pub fn pick_row(&mut self, row: &PickerRow) {
        if row.kind.only_folds() {
            return self.fold_picker(row);
        }
        let Some(scope) = self.scope_of(row.pick.as_ref()) else { return };
        let Some(picker) = self.picker.take() else { return };
        match picker.purpose {
            Purpose::View => self.set_scope(scope),
            Purpose::Move(id) => self.move_to_scope(&id, scope),
            Purpose::File => {
                if let Some(new) = &mut self.new {
                    new.scope = scope;
                    new.title.focused = true;
                }
            }
        }
    }

    pub fn fold_picker(&mut self, row: &PickerRow) {
        let (Some(open), Some(picker)) = (row.open, &mut self.picker) else { return };
        match (row.kind, &row.project, &row.folds) {
            (RowKind::Repo, Some(id), _) => drop(picker.folds.repos.insert(id.clone(), !open)),
            (RowKind::MoreRepos, _, Some(space)) => drop(picker.folds.more.insert(space.clone(), !open)),
            (RowKind::Matches, ..) => picker.folds.matches = Some(!open),
            _ => return,
        }
        if let Some(at) = self.picker_rows().iter().position(|r| r.is(row))
            && let Some(picker) = &mut self.picker
        {
            picker.cursor = at;
        }
    }

    pub fn browse_space(&mut self, space: Option<String>) {
        if let Some(picker) = &mut self.picker {
            picker.space = space;
            picker.cursor = 0;
            picker.query.focused = true;
        }
    }

    pub fn toggle_archived(&mut self) {
        if let Some(picker) = &mut self.picker {
            picker.archived ^= true;
            picker.cursor = 0;
        }
    }

    pub fn picker_typed(&mut self) {
        if let Some(picker) = &mut self.picker {
            picker.cursor = 0;
            picker.folds.matches = None;
        }
    }

    pub fn close_picker(&mut self) {
        self.picker = None;
    }

    /// The key of the row to scroll to after the picker opened.
    pub(super) fn picker_reveal(&mut self) -> Option<String> {
        let picker = self.picker.as_mut()?;
        (std::mem::take(&mut picker.follow) && picker.cursor > 0).then(|| item_key(picker.cursor))
    }

    pub(super) fn picker_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if ev.mods.shift && chord(ev, tx.key_base()) == Some('a') {
            self.toggle_archived();
            return true;
        }
        if !ev.mods.shift && chord(ev, tx.key_base()) == Some('p') {
            self.close_picker();
            return true;
        }
        if ev.mods.cmd || ev.mods.alt || ev.mods.ctrl {
            return false;
        }
        let rows = self.picker_rows();
        let spaces: Vec<Option<String>> =
            std::iter::once(None).chain(self.projects().spaces.iter().map(|s| Some(s.name.clone()))).collect();
        let Some(picker) = &mut self.picker else { return false };
        let at = picker.cursor.min(rows.len().saturating_sub(1));
        match &ev.key {
            Key::Escape => self.close_picker(),
            Key::Tab => {
                let here = spaces.iter().position(|s| *s == picker.space).unwrap_or_default();
                let step = if ev.mods.shift { spaces.len() - 1 } else { 1 };
                let next = spaces[(here + step) % spaces.len()].clone();
                self.browse_space(next);
            }
            Key::Down | Key::Up => {
                picker.cursor = if matches!(ev.key, Key::Down) { (at + 1).min(rows.len().saturating_sub(1)) } else { at.saturating_sub(1) };
                tx.scroll_into_view(item_key(picker.cursor));
            }
            Key::Enter => {
                if let Some(row) = rows.get(at) {
                    self.pick_row(row);
                }
            }
            Key::Right if rows.get(at).is_some_and(|r| r.open == Some(false)) => self.fold_picker(&rows[at]),
            Key::Left if rows.get(at).is_some_and(|r| r.child || r.open == Some(true)) => {
                let up = if rows[at].child { (0..at).rev().find(|i| !rows[*i].child).unwrap_or(at) } else { at };
                self.fold_picker(&rows[up]);
                if let Some(picker) = &mut self.picker {
                    picker.cursor = up;
                }
            }
            _ => return false,
        }
        true
    }
}

/// How many todos carry each tag, the most used first.
pub(super) fn tag_counts<'a>(items: impl Iterator<Item = &'a TodoItem>) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<&String, usize> = BTreeMap::new();
    items.flat_map(|i| &i.tags).for_each(|t| *counts.entry(t).or_default() += 1);
    let mut counts: Vec<(String, usize)> = counts.into_iter().map(|(t, n)| (t.clone(), n)).collect();
    counts.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    counts
}
