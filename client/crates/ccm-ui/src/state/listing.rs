//! The session list as this window orders it: which top-level rows the filters admit, each row's status and tier with
//! what its attached workers add, the open session held among the unread while it is read, and each remote's link.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use ccm_domain::backend::projects::Place;
use ccm_domain::{MachineId, SessionId, SessionRow};
use rune::Tx;

use super::{State, catalog, status};
use crate::list::filter::{Candidate, Reads, last_turn_ms};
use crate::list::tier::{self, Tier};
use crate::tokens::glyphs::Status;

/// The session `State::held` keeps among the unread, and its `turn_mark` when held: any turn since lets it go.
pub(super) struct Held {
    id: SessionId,
    mark: (u64, Option<i64>),
}

impl State {
    /// The rows the filters admit, grouped by tier in the sort's order; a picked row the filters hide leaves the
    /// selection. With a time filter set, the list is due again when the first listed row ages out of it.
    pub(super) fn relist(&mut self) {
        self.list(true);
    }

    /// `relist` after a status moved: an unchanged order leaves the list as drawn.
    pub(super) fn regroup(&mut self) {
        self.list(false);
    }

    /// A user's re-sort or filter: the open session leaves the unread for its true tier.
    pub(super) fn resort(&mut self) {
        self.held = None;
        self.sync_relaunch_filters();
        self.relist();
    }

    pub(super) fn sync_relaunch_filters(&self) {
        let filters = crate::update::RelaunchFilters {
            text: self.filters.text.text.clone(),
            project: self.filters.project.clone(),
            provider: self.filters.provider,
            machine: self.filters.machine.clone(),
            tags: self.filters.tags.clone(),
            window: self.filters.window,
            sort: self.sort,
        };
        let seed = crate::SessionSeed { sidebar: Some(self.sidebar.snapshot()), filters: Some(filters), ..Default::default() };
        self.shared.set_relaunch_state(&self.key, seed.encode());
    }

    fn list(&mut self, always: bool) {
        self.tally_workers();
        let unheld = |held: &Held| {
            Some(&held.id) != self.active.as_ref()
                || self.turn_mark(&held.id) != held.mark
                || self.data.row(&held.id).is_some_and(|r| {
                    matches!(Tier::of(self.own_status(r)), Tier::Waiting | Tier::Running | Tier::Background)
                        || self.status_tier(r) == Tier::Waiting
                })
        };
        if self.held.as_ref().is_some_and(unheld) {
            self.held = None;
        }
        let (mut visible, mut away) = self.admitted();
        let window = self.filters.window;
        let shown = visible.iter().chain(&away).filter_map(|&at| self.row_at(at));
        self.relist_at = window.and_then(|w| shown.map(|r| last_turn_ms(r) + w.span_ms() + 1).min());
        self.listed = self
            .top_level()
            .filter(|(_, r)| match self.place_of(r) {
                Place::Hidden => false,
                Place::Workspace(w) => !self.data.projects.tucked(w),
                Place::Stray => true,
            })
            .filter(|(_, r)| !self.is_archived(r))
            .count();
        let split = (visible.len(), away.len());
        if self.archive.open {
            visible.append(&mut away);
        }
        if !always && visible == self.visible && split == (self.archive.active, self.archive.held) {
            return;
        }
        (self.archive.active, self.archive.held) = split;
        let shown: BTreeSet<&SessionId> = visible.iter().filter_map(|&at| self.row_at(at)).map(|r| &r.id).collect();
        let selection = self.selection.iter().filter(|id| shown.contains(id)).cloned().collect();
        self.selection = selection;
        self.visible = visible;
        self.list_version += 1;
    }

    /// The top-level rows the filters admit, in list order, then the archived ones among them in the sort's.
    fn admitted(&self) -> (Vec<usize>, Vec<usize>) {
        let labels: BTreeMap<&MachineId, String> = if self.data.has_remotes() {
            let machines: BTreeSet<&MachineId> = self.data.rows.iter().map(|r| &r.machine).collect();
            machines.into_iter().map(|m| (m, self.data.label_of(m))).collect()
        } else {
            BTreeMap::new()
        };
        let candidate = |row| Candidate { row, place: self.place_of(row), machine: labels.get(&row.machine).map(String::as_str) };
        let reads = Reads { meta: &self.data.meta, projects: &self.data.projects, now_ms: self.shared.now_ms() };
        let mut admitted: Vec<usize> =
            self.top_level().filter(|(_, row)| self.filters.admits(&candidate(row), &reads)).map(|(at, _)| at).collect();
        let all: Vec<&SessionRow> = self.data.rows.iter().collect();
        self.sort.order(&mut admitted, &all, &self.data.meta, |r| self.project_name(r));
        let (away, mut visible): (Vec<usize>, Vec<usize>) =
            admitted.into_iter().partition(|&at| all.get(at).is_some_and(|r| self.is_archived(r)));
        tier::group(&mut visible, |at| all.get(at).map_or(Tier::Other, |r| self.tier_of(r)));
        (visible, away)
    }

    /// Workers attached under the sessions the list counts; an archived owner's hide with it.
    pub fn listed_workers(&self) -> usize {
        self.workers.listed_attached(|owner| self.data.row(owner).is_some_and(|r| !self.is_archived(r)))
    }

    pub(super) fn row_at(&self, at: usize) -> Option<&SessionRow> {
        self.data.rows.get(at)
    }

    /// Every row the Sessions tab can list, by its place in `row_at`: no other session speaks for it, and it is no
    /// automation's. Its filters, counts and selector all start from these.
    pub(super) fn top_level(&self) -> impl Iterator<Item = (usize, &SessionRow)> {
        self.data.rows.iter().enumerate().filter(|(_, r)| !self.workers.graph().is_attached(&r.id) && !self.workers.is_apart(&r.id))
    }

    /// Holds the open session among the unread while it reads as unread, before it is marked read.
    pub(super) fn hold_active(&mut self) {
        if let Some(id) = self.active.as_ref().filter(|id| self.data.row(id).is_some_and(|r| self.status_tier(r) == Tier::Unread)) {
            self.held = Some(Held { id: id.clone(), mark: self.turn_mark(id) });
        }
    }

    /// Any of `sessions` held among the unread is let go; another keeps its place.
    pub(super) fn release_held(&mut self, sessions: &[SessionId]) {
        self.held.take_if(|held| sessions.contains(&held.id));
    }

    /// A turn on the held session since it was held, which may have run whole between this window's frames.
    pub(super) fn held_turned(&self) -> bool {
        self.held.as_ref().is_some_and(|held| self.turn_mark(&held.id) != held.mark)
    }

    /// Moves with every turn `id` takes: its fold's count of prompts sent and turns started anywhere in the app, and its
    /// row's last turn, which a CLI outside the app moves too.
    fn turn_mark(&self, id: &SessionId) -> (u64, Option<i64>) {
        (self.data.chat_of(id).map_or(0, |c| c.turns), self.data.row(id).map(last_turn_ms))
    }

    fn tier_of(&self, row: &SessionRow) -> Tier {
        match self.status_tier(row) {
            // Reading a reply takes its owner out of the unread even while workers run on.
            Tier::Other | Tier::Background if self.held.as_ref().is_some_and(|held| held.id == row.id) => Tier::Unread,
            live => live,
        }
    }

    fn status_tier(&self, row: &SessionRow) -> Tier {
        Tier::of(self.row_status(row))
    }

    /// A row's dot: its own status, and what its attached workers add to it.
    pub fn row_status(&self, row: &SessionRow) -> Status {
        let own = self.own_status(row);
        self.workers.tally(&row.id).map_or(own, |workers| tier::roll_up(own, workers))
    }

    /// Whether `row`'s session has a question open that its CLI does not wait on. An attached worker's is its supervisor's.
    pub fn asks(&self, row: &SessionRow) -> bool {
        self.data.asks(row) && !self.workers.graph().is_attached(&row.id)
    }

    /// A row's own dot: what its session does, or that it waits for the user while it asks something, though it works on
    /// or has ended its turn.
    pub fn own_status(&self, row: &SessionRow) -> Status {
        if self.asks(row) && !self.offline(&row.machine) { Status::Waiting } else { self.work_status(row) }
    }

    /// What `row`'s session does itself, whatever it asks without waiting: an offline machine's last-known Running or
    /// Waiting session is a ring in the rest, an unread reply still unread. An attached worker's reply is its supervisor's to read, so it never reads as unread.
    pub fn work_status(&self, row: &SessionRow) -> Status {
        let unread = self.data.unread(row) && !self.workers.graph().is_attached(&row.id);
        match status(row, self.data.activity_of(&row.id), unread) {
            Status::Running | Status::Background | Status::Waiting if self.offline(&row.machine) => {
                if unread {
                    Status::Unread
                } else {
                    Status::Offline
                }
            }
            live => live,
        }
    }

    /// How `machine` reads in this window; This Mac is always up.
    pub fn link_of(&self, machine: &MachineId) -> catalog::Link {
        self.links.get(machine).copied().unwrap_or(catalog::Link::Up)
    }

    pub fn offline(&self, machine: &MachineId) -> bool {
        self.link_of(machine) == catalog::Link::Offline
    }

    /// Takes each remote's link at the backend's clock; true when one moved, so the list regroups. The next change on
    /// its own is when the window wakes again.
    pub(super) fn follow_links(&mut self, tx: &mut Tx) -> bool {
        let now = self.shared.now_ms();
        let links: BTreeMap<_, _> = self.data.remotes().filter_map(|m| Some((m.id.clone()?, m.link(now)))).collect();
        if let Some(next) = self.data.remotes().filter_map(|m| m.next_change(now)).min() {
            tx.wake_after(Duration::from_millis((next - now).unsigned_abs()));
        }
        if links == self.links {
            return false;
        }
        self.links = links;
        self.relist();
        true
    }
}
