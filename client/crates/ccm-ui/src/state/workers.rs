//! Spawned workers as this window lists them: who speaks for whom (`WorkerGraph`), what each owner's workers do now, and
//! how long each has waited for an answer.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use ccm_domain::backend::MetaCommand;
use ccm_domain::backend::projects::Place;
use ccm_domain::workers::{Owner, WorkerGraph, WorkerTally, is_escalated, next_escalation_ms, tally};
use ccm_domain::{SessionId, SessionRow, SessionState};
use rune::Tx;

use super::{State, Surface};
use crate::list::Admission;
use crate::list::automations::isolated;
use crate::list::filter::{Candidate, Reads};
use crate::tokens::glyphs::Status;

mod popover;
pub use popover::{Popover, WORKERS_POPOVER, entry_key, on_workers_key};

/// What a deleted parent goes by.
pub const DELETED: &str = "Deleted session";

#[derive(Default)]
pub struct Workers {
    graph: WorkerGraph,
    /// The automations' sessions and every worker below them, which only the Automations tab lists.
    apart: BTreeSet<SessionId>,
    /// Each listed session's place in `Data::rows`.
    at: HashMap<SessionId, usize>,
    /// By the owner's id; only owners with workers.
    tallies: BTreeMap<SessionId, WorkerTally>,
    /// What each attached worker does; an offline machine's do nothing.
    states: BTreeMap<SessionId, SessionState>,
    /// Since when each waiting worker has waited: its host's word, else when this window first saw it.
    waits: BTreeMap<SessionId, i64>,
    /// The waiting workers that need the user, not only their supervisor.
    escalated: BTreeSet<SessionId>,
    /// When the next waiting worker escalates.
    due: Option<i64>,
    /// The rows that show only through their workers.
    pub(super) admitted: BTreeMap<SessionId, Admission>,
    pub popover: Popover,
}

impl Workers {
    pub fn graph(&self) -> &WorkerGraph {
        &self.graph
    }

    /// Whether `session` is an automation's, which the Sessions tab neither lists nor counts.
    pub fn is_apart(&self, session: &SessionId) -> bool {
        self.apart.contains(session)
    }

    /// Workers attached under listed sessions; orphans of a deleted parent stay hidden.
    pub fn listed_attached(&self) -> usize {
        self.tallies.iter().filter(|(id, _)| self.at.contains_key(*id) && !self.is_apart(id)).map(|(_, t)| t.total).sum()
    }

    /// What `owner`'s attached workers do; `None` without any.
    pub fn tally(&self, owner: &SessionId) -> Option<&WorkerTally> {
        self.tallies.get(owner)
    }

    pub fn state(&self, worker: &SessionId) -> SessionState {
        self.states.get(worker).copied().unwrap_or_default()
    }

    pub fn waiting_since(&self, worker: &SessionId) -> Option<i64> {
        self.waits.get(worker).copied()
    }

    /// How the filters let `row` show, when only its workers did.
    pub fn admission(&self, row: &SessionId) -> Option<Admission> {
        self.admitted.get(row).copied()
    }

    fn owner(&self, row: &SessionId) -> Owner {
        if self.at.contains_key(row) { Owner::Session(row.clone()) } else { Owner::DeletedParent(row.clone()) }
    }
}

/// `n` workers, in words.
pub fn workers(n: usize) -> String {
    if n == 1 { "1 worker".to_owned() } else { format!("{n} workers") }
}

impl State {
    /// The list, the meta or the registry changed: who owns whom is read again from every session, whatever the filters show.
    pub(super) fn follow_workers(&mut self) {
        let rows = &self.data.rows;
        let owned = |r: &SessionRow| r.automation.is_some() || matches!(self.data.place_of(r), Place::Workspace(w) if w.automation);
        let apart = isolated(rows, owned);
        let graph = WorkerGraph::parted(rows, &self.data.meta, &apart);
        let at: HashMap<SessionId, usize> = rows.iter().enumerate().map(|(at, r)| (r.id.clone(), at)).collect();
        (self.workers.graph, self.workers.at, self.workers.apart) = (graph, at, apart);
        self.tally_workers();
        if self.workers_owner().is_none() {
            self.overlays.close_surface(&Surface::Workers);
        }
        self.follow_delete_ask();
    }

    /// What every owner's workers do now, and when the next one waiting on a busy supervisor turns to the user.
    pub(super) fn tally_workers(&mut self) {
        let now = self.shared.now_ms();
        let mut hosts = HashMap::new();
        for host in self.data.activity.iter() {
            hosts.entry(&host.session).or_insert(host);
        }
        let w = &self.workers;
        let state = |id: &SessionId| {
            let row = self.data.rows.get(*w.at.get(id)?)?;
            let live = hosts.get(id).map_or(row.state, |h| h.state);
            Some(if self.offline(&row.machine) { SessionState::Idle } else { live })
        };
        let attached = self.data.rows.iter().map(|r| &r.id).filter(|id| w.graph.is_attached(id));
        let states: BTreeMap<SessionId, SessionState> = attached.filter_map(|id| Some((id.clone(), state(id)?))).collect();
        let since = |id: &SessionId| hosts.get(id).and_then(|h| h.waiting_since_ms).or_else(|| w.waiting_since(id)).unwrap_or(now);
        let asking = states.iter().filter(|(_, state)| **state == SessionState::AwaitingInput);
        let waits: BTreeMap<SessionId, i64> = asking.map(|(id, _)| (id.clone(), since(id))).collect();
        let wait = |id: &SessionId| waits.get(id).copied();
        let urgent =
            |(id, since): (&SessionId, &i64)| is_escalated(w.graph.supervisor(id).and_then(state), Some(*since), now).then(|| id.clone());
        let escalated = waits.iter().filter_map(urgent).collect();
        let owners = self
            .data
            .rows
            .iter()
            .map(|r| Owner::Session(r.id.clone()))
            .chain(w.graph.deleted_stubs().into_iter().map(Owner::DeletedParent));
        let tallies = owners
            .filter(|owner| w.graph.worker_count(owner) > 0)
            .map(|owner| (owner.id().clone(), tally(&w.graph, &owner, state, wait, now)))
            .collect();
        let due = next_escalation_ms(&w.graph, state, wait, now);
        let w = &mut self.workers;
        (w.tallies, w.states, w.waits, w.escalated, w.due) = (tallies, states, waits, escalated, due);
    }

    /// Regroups once a worker's wait escalates, and wakes the window for the next; true when one did.
    pub(super) fn follow_escalation(&mut self, tx: &mut Tx) -> bool {
        let now = self.shared.now_ms();
        let escalates = self.workers.due.is_some_and(|due| due <= now);
        if escalates {
            self.regroup();
        }
        if let Some(due) = self.workers.due {
            tx.wake_after(Duration::from_millis((due - now).max(1).unsigned_abs()));
        }
        escalates
    }

    /// The top-level row that speaks for `session`: its own, or an attached worker's owner's.
    pub fn row_for(&self, session: &SessionId) -> SessionId {
        self.workers.graph.owner_of(session).map_or_else(|| session.clone(), |owner| owner.id().clone())
    }

    /// The session a press on `row` opens: its own, or a deleted parent's newest worker.
    pub(super) fn opened_by(&self, row: &SessionId) -> SessionId {
        let newest =
            (!self.workers.at.contains_key(row)).then(|| self.workers.graph.descendants(&self.workers.owner(row)).into_iter().next());
        newest.flatten().unwrap_or_else(|| row.clone())
    }

    /// The rows of every worker attached under `owner`, newest turn first.
    pub(super) fn workers_under(&self, owner: &SessionId) -> Vec<&SessionRow> {
        let ids = self.workers.graph.descendants(&self.workers.owner(owner));
        ids.iter().filter_map(|id| self.data.rows.get(*self.workers.at.get(id)?)).collect()
    }

    /// The open session, while it is an attached worker.
    pub fn viewing_worker(&self) -> Option<&SessionId> {
        self.active.as_ref().filter(|id| self.workers.graph.is_attached(id))
    }

    /// The row the open session is under, once it has workers: what the header's button and the popover are about.
    pub fn workers_owner(&self) -> Option<SessionId> {
        self.active.as_ref().map(|id| self.row_for(id)).filter(|owner| self.workers.tallies.contains_key(owner))
    }

    /// What `session` goes by among its workers, a deleted parent without its count.
    pub fn worker_name(&self, session: &SessionId) -> String {
        if self.data.row(session).is_none() { DELETED.to_owned() } else { self.data.name_of(session) }
    }

    /// Whether `words` (lowercase) find `worker` as the sidebar's name box finds a session.
    fn worker_matches(&self, worker: &SessionId, words: &str) -> bool {
        let Some(row) = self.data.row(worker) else { return false };
        let machine = self.data.has_remotes().then(|| self.data.label_of(&row.machine));
        let reads = Reads { meta: &self.data.meta, projects: &self.data.projects, now_ms: self.shared.now_ms() };
        Candidate { row, place: self.place_of(row), machine: machine.as_deref() }.named(words, &reads)
    }

    /// An attached worker's dot: one still waiting on its supervisor is only at work.
    pub fn worker_status(&self, row: &SessionRow) -> Status {
        match self.own_status(row) {
            Status::Waiting if !self.workers.escalated.contains(&row.id) => Status::Background,
            status => status,
        }
    }

    /// Keeps `worker` in the sidebar as a row of its own, or returns it to the session that spawned it.
    pub fn set_promoted(&mut self, worker: SessionId, promoted: bool) {
        self.edit_meta(MetaCommand::SetPromoted { session: worker.clone(), promoted });
        if self.active.as_ref() == Some(&worker) {
            self.owe_reveal(Some(worker));
        }
    }

    /// Everything a delete of `targets` takes: each with the workers attached under it, the sessions before the workers.
    pub(super) fn delete_targets(&self, targets: &[SessionId]) -> Vec<SessionId> {
        let mut all = self.workers.graph.delete_set(targets);
        all.retain(|id| self.workers.at.contains_key(id));
        all.sort_by_key(|id| self.workers.graph.is_attached(id));
        all
    }
}
