//! The list's filters (name box, project, provider, tags, time) and its sort. A row shows when every filter that is
//! set admits it; the sort orders what shows, ties keeping discovery's newest-first order.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use ccm_domain::backend::projects::Place;
use ccm_domain::backend::{MetaDoc, ProjectsDoc};
use ccm_domain::{MachineId, Provider, SessionId, SessionRow};
use rune::TextEdit;

use super::projects::ProjectPick;
use super::registry::row_label;
use super::time::TimeWindow;
use crate::state::display_name;

#[derive(Clone, Debug, Default)]
pub struct Filters {
    /// Names only: a row's project, alias, title or latest prompt, case-insensitively.
    pub text: TextEdit,
    pub project: Option<ProjectPick>,
    pub provider: Option<Provider>,
    /// One machine's sessions; offered only while a remote is configured.
    pub machine: Option<MachineId>,
    /// Any of these tags.
    pub tags: BTreeSet<String>,
    pub window: Option<TimeWindow>,
}

/// The time of a row's last real turn, else its file's.
pub fn last_turn_ms(row: &SessionRow) -> i64 {
    row.last_event_ms.unwrap_or(row.mtime_ms)
}

impl Filters {
    pub fn is_empty(&self) -> bool {
        self.text.text.trim().is_empty()
            && self.project.is_none()
            && self.provider.is_none()
            && self.machine.is_none()
            && self.tags.is_empty()
            && self.window.is_none()
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.project = None;
        self.provider = None;
        self.machine = None;
        self.tags.clear();
        self.window = None;
    }

    /// Why the row of `owner` shows, if it does: never a hidden one, and never a tucked workspace unless picked directly.
    /// The name box and the work filter also look at the `workers` under it; the others read the owner alone.
    pub fn admission<'a, W: Iterator<Item = Candidate<'a>>>(
        &self,
        owner: &Candidate<'a>,
        workers: impl Fn() -> W,
        reads: &Reads<'_>,
    ) -> Option<Admission> {
        if owner.place == Place::Hidden || !self.admits_facts(owner.row, reads) {
            return None;
        }
        let words = self.text.text.trim().to_lowercase();
        let named = words.is_empty() || owner.named(&words, reads);
        let here = match &self.project {
            Some(pick) => pick.admits(owner.row, owner.place, reads.projects),
            None if matches!(owner.place, Place::Workspace(w) if reads.projects.tucked(w)) => return None,
            None => true,
        };
        if named && here {
            return Some(Admission::Own);
        }
        // One worker has to make up for all the owner lacks.
        let ran_there = |w: &Candidate<'_>| self.project.as_ref().is_none_or(|p| p.admits(w.row, w.place, reads.projects));
        let found = workers().filter(|w| (named || w.named(&words, reads)) && (here || ran_there(w))).count();
        (found > 0).then_some(if named { Admission::Here(found) } else { Admission::Matching(found) })
    }

    /// The tag, provider, machine and time filters, which only a session's own row answers.
    fn admits_facts(&self, row: &SessionRow, reads: &Reads<'_>) -> bool {
        let own = reads.meta.sessions.get(row.id.as_str());
        // Machines merge tags by name in any case, so a remote's `Bug` is the filter's `bug`.
        let picked = |t: &String| self.tags.iter().any(|f| f.eq_ignore_ascii_case(t));
        let tagged = self.tags.is_empty() || own.is_some_and(|m| m.tags.iter().any(picked));
        tagged
            && self.provider.is_none_or(|p| p == row.provider)
            && self.machine.as_ref().is_none_or(|m| *m == row.machine)
            && self.window.is_none_or(|w| w.admits(last_turn_ms(row), reads.now_ms))
    }
}

/// What the filters read beside the rows; the time filter counts back from `now_ms`.
pub struct Reads<'a> {
    pub meta: &'a MetaDoc,
    pub projects: &'a ProjectsDoc,
    pub now_ms: i64,
}

/// A session the filters test: its row, where its folder stands and, while remotes are configured, its machine's name.
pub struct Candidate<'a> {
    pub row: &'a SessionRow,
    pub place: Place<'a>,
    pub machine: Option<&'a str>,
}

impl Candidate<'_> {
    /// Whether `words` (lowercase) are in its names: alias, title, latest prompt, project or machine.
    pub fn named(&self, words: &str, reads: &Reads<'_>) -> bool {
        let (name, prompt) = display_name(self.row, reads.meta.sessions.get(self.row.id.as_str()));
        let project = row_label(reads.projects, self.place, self.row, None).text();
        [Some(name.as_str()), Some(project.as_str()), Some(self.row.title.as_str()), prompt.as_deref(), self.machine]
            .into_iter()
            .flatten()
            .any(|field| field.to_lowercase().contains(words))
    }
}

/// How the filters came to show a row: by itself, or only through this many of its workers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    Own,
    /// Workers the name box matches, in the picked work where the owner is not.
    Matching(usize),
    /// Workers that ran in the picked work.
    Here(usize),
}

impl Admission {
    /// What the row says in its prompt's place.
    pub fn says(self) -> Option<String> {
        match self {
            Admission::Own => None,
            Admission::Matching(1) => Some("1 worker matches".to_owned()),
            Admission::Matching(n) => Some(format!("{n} workers match")),
            Admission::Here(1) => Some("1 worker here".to_owned()),
            Admission::Here(n) => Some(format!("{n} workers here")),
        }
    }
}

/// A column of the sort header.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Column {
    /// Project, A to Z.
    Project,
    /// The name a row shows (alias first), A to Z.
    Title,
    /// Last turn, oldest first.
    #[default]
    Updated,
    /// Context size, smallest first.
    Tokens,
}

impl Column {
    pub const ALL: [Column; 4] = [Column::Project, Column::Title, Column::Updated, Column::Tokens];

    pub fn label(self) -> &'static str {
        match self {
            Column::Project => "Work",
            Column::Title => "Title",
            Column::Updated => "Updated",
            Column::Tokens => "Tokens",
        }
    }

    /// Its header's key.
    pub fn key(self) -> &'static str {
        match self {
            Column::Project => "sort-project",
            Column::Title => "sort-title",
            Column::Updated => "sort-updated",
            Column::Tokens => "sort-tokens",
        }
    }
}

/// The list's order: a column, and whether it runs descending (the newest, largest or Z first).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub column: Column,
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Sort {
        Sort { column: Column::Updated, descending: true }
    }
}

impl Sort {
    /// A press on `column`'s header: the sorted column flips, another starts descending.
    pub fn pressed(self, column: Column) -> Sort {
        if column == self.column { Sort { descending: !self.descending, ..self } } else { Sort { column, descending: true } }
    }

    /// Orders `at` (indices into `rows`, newest first) by this sort, `project` naming a row's project; the sort is stable either way, so ties stay newest
    /// first.
    pub fn order(self, at: &mut [usize], rows: &[&SessionRow], meta: &MetaDoc, project: impl Fn(&SessionRow) -> String) {
        let row = |i: &usize| rows.get(*i).copied();
        let name = |i: &usize| row(i).map(|r| display_name(r, meta.sessions.get(r.id.as_str())).0.to_lowercase()).unwrap_or_default();
        let project = |i: &usize| row(i).map(|r| project(r).to_lowercase()).unwrap_or_default();
        let updated = |i: &usize| row(i).map_or(i64::MIN, last_turn_ms);
        let tokens = |i: &usize| row(i).map_or(0, |r| r.total_tokens);
        match (self.column, self.descending) {
            (Column::Project, false) => at.sort_by_cached_key(project),
            (Column::Project, true) => at.sort_by_cached_key(|i| Reverse(project(i))),
            (Column::Title, false) => at.sort_by_cached_key(name),
            (Column::Title, true) => at.sort_by_cached_key(|i| Reverse(name(i))),
            (Column::Updated, false) => at.sort_by_key(updated),
            (Column::Updated, true) => at.sort_by_key(|i| Reverse(updated(i))),
            (Column::Tokens, false) => at.sort_by_key(tokens),
            (Column::Tokens, true) => at.sort_by_key(|i| Reverse(tokens(i))),
        }
    }
}

/// The rows from `anchor` to `target` in the list's `order`, both included, as a ⇧-click picks them; `target` alone
/// when the anchor is not listed.
pub fn range(order: &[&SessionId], anchor: Option<&SessionId>, target: &SessionId) -> Vec<SessionId> {
    let at = |id: &SessionId| order.iter().position(|o| *o == id);
    match (anchor.and_then(at), at(target)) {
        (Some(a), Some(b)) => order[a.min(b)..=a.max(b)].iter().map(|id| (*id).clone()).collect(),
        _ => vec![target.clone()],
    }
}
